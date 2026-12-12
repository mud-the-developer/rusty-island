//! ModemManager status on the system bus. The only operations beyond property and object reads are
//! `Signal.Setup(5)` (only at a known rate of zero) and `GetCellInfo` (only while the notch view is shown).
//! The polling rate belongs to ModemManager: it continues sampling signal every five seconds after we exit.

use super::desk::DeskMsg;
use island_core::bar::{Cell, CellState, CellTech};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    num::NonZeroU32,
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};
use zbus::{
    Error, MatchRule, Message,
    blocking::{Connection, MessageIterator, connection::Builder},
    message::{Sequence, Type},
    zvariant::{Dict, OwnedObjectPath, OwnedValue, Structure, Value},
};

const NAME: &str = "org.freedesktop.ModemManager1";
const ROOT: &str = "/org/freedesktop/ModemManager1";
const MODEM: &str = "org.freedesktop.ModemManager1.Modem";
const GPP: &str = "org.freedesktop.ModemManager1.Modem.Modem3gpp";
const SIGNAL: &str = "org.freedesktop.ModemManager1.Modem.Signal";
const OBJ: &str = "org.freedesktop.DBus.ObjectManager";
const PROPS: &str = "org.freedesktop.DBus.Properties";
const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const POLL: Duration = Duration::from_secs(5);
const TIMEOUT: Duration = Duration::from_secs(4);
const RETRY: Duration = Duration::from_secs(1);
const MAX_RETRY: Duration = Duration::from_secs(30);

type Props = HashMap<String, OwnedValue>;
type Ifaces = HashMap<String, Props>;
type Objects = BTreeMap<String, Ifaces>;

enum Event {
    Shown(bool),
    Stop,
    Bus(u64, zbus::Result<Message>),
}

/// The main thread sends transitions, not frames. Dropping the handle stops both reader threads.
pub(super) struct View {
    events: mpsc::Sender<Event>,
    shown: bool,
}

impl View {
    pub(super) fn set_shown(&mut self, shown: bool) {
        if self.shown != shown {
            self.shown = shown;
            let _ = self.events.send(Event::Shown(shown));
        }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        let _ = self.events.send(Event::Stop);
    }
}

pub(super) fn spawn(tx: Sender<DeskMsg>) -> View {
    let (events, rx) = mpsc::channel();
    let forward = events.clone();
    super::control::short("modem", move || reconnect(&tx, &rx, &forward));
    View { events, shown: false }
}

fn reconnect(tx: &Sender<DeskMsg>, rx: &Receiver<Event>, forward: &mpsc::Sender<Event>) {
    let mut reader = Reader::default();
    let mut delay = RETRY;
    for bus_epoch in 0.. {
        let start = Instant::now();
        let result = Builder::system().and_then(|b| b.method_timeout(TIMEOUT).build()).and_then(|conn| {
            let result = run(&conn, &mut reader, tx, rx, forward, bus_epoch);
            let _ = conn.close();
            result
        });
        let Err(error) = result else { break };
        reader.lost_view();
        reader.pending = None;
        reader.setup_pending.clear();
        if !reader.publish(tx, None) {
            break;
        }
        if delay == RETRY {
            eprintln!("rusty-island: ModemManager: {error}");
        }
        if start.elapsed() >= MAX_RETRY {
            delay = RETRY;
        }
        let until = Instant::now() + delay;
        loop {
            match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(_) => {} // The old surface's request does not reopen a view after the reader publishes None.
                Err(RecvTimeoutError::Timeout) => break,
            }
        }
        delay = (delay * 2).min(MAX_RETRY);
    }
}

/// A blocking iterator forwards both signals and method replies in bus order. The reducer can wait on that
/// same channel for the main thread's show/hide command or a poll deadline without polling the bus when idle.
fn run(conn: &Connection, reader: &mut Reader, tx: &Sender<DeskMsg>, rx: &Receiver<Event>, forward: &mpsc::Sender<Event>, epoch: u64) -> zbus::Result<()> {
    let messages = MessageIterator::from(conn);
    let forward = forward.clone();
    thread::Builder::new().name("modem-bus".into()).spawn(move || {
        for msg in messages {
            let done = msg.is_err();
            if forward.send(Event::Bus(epoch, msg)).is_err() || done {
                return;
            }
        }
        let _ = forward.send(Event::Bus(epoch, Err(Error::Failure("system bus closed".into()))));
    })?;
    for rule in [
        MatchRule::builder().msg_type(Type::Signal).sender(NAME)?.path_namespace(ROOT)?.build(),
        MatchRule::builder().msg_type(Type::Signal).sender(BUS)?.interface(BUS)?.member("NameOwnerChanged")?.add_arg(NAME)?.build(),
    ] {
        conn.call_method(Some(BUS), BUS_PATH, Some(BUS), "AddMatch", &(rule.to_string(),))?;
    }
    let (owner, position) = owner(conn)?;
    if reader.server != conn.server_guid() {
        reader.server = conn.server_guid().into();
        reader.setup_attempted.clear();
        reader.cell_info_blocked.clear();
    }
    reader.owner_position = position;
    reader.snapshot(conn, owner)?;
    if !reader.update(tx) {
        return Ok(());
    }
    let mut event = None;
    loop {
        // Apply already-queued bus updates and view commands before taking an action at a deadline.
        while let Some(e) = event.take().or_else(|| rx.try_recv().ok()) {
            let alive = match e {
                Event::Stop => return Ok(()),
                Event::Shown(shown) => {
                    reader.set_shown(shown && reader.active.is_some());
                    reader.update(tx)
                }
                Event::Bus(bus_epoch, msg) if bus_epoch == epoch => reader.message(conn, msg?, tx)?,
                Event::Bus(..) => true,
            };
            if !alive {
                return Ok(());
            }
        }
        if !reader.poll(conn, tx)? {
            return Ok(());
        }
        event = if let Some(deadline) = reader.deadline() {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(e) => Some(e),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        } else if let Ok(e) = rx.recv() {
            Some(e)
        } else {
            return Ok(());
        };
    }
}

/// Read the owner without starting the service; a queued signal older than this reply cannot replace it.
fn owner(conn: &Connection) -> zbus::Result<(String, Sequence)> {
    match conn.call_method(Some(BUS), BUS_PATH, Some(BUS), "GetNameOwner", &(NAME,)) {
        Ok(m) => Ok((m.body().deserialize()?, m.recv_position())),
        Err(Error::MethodError(name, _, m)) if name.as_str() == "org.freedesktop.DBus.Error.NameHasNoOwner" => Ok((String::new(), m.recv_position())),
        Err(e) => Err(e),
    }
}

#[derive(Default)]
struct Reader {
    server: String,
    owner: String,
    owner_position: Sequence,
    snapshot_position: Sequence,
    objects: Objects,
    active: Option<String>,
    last: Option<Cell>,
    setup_attempted: HashSet<String>,
    setup_pending: HashMap<NonZeroU32, Instant>,
    cell_info_blocked: HashSet<String>,
    next_poll: Option<Instant>,
    /// Results refer to the modem object, RAT/registration and showing that submitted the request.
    data_epoch: u64,
    pending: Option<Pending>,
    ids: CellIds,
}

struct Pending {
    serial: NonZeroU32,
    object: Option<String>,
    data_epoch: u64,
    /// Once this expires we clear the UI, but keep the slot until the reply: a local timeout cannot cancel a call.
    deadline: Option<Instant>,
}

impl Reader {
    fn snapshot(&mut self, conn: &Connection, owner: String) -> zbus::Result<()> {
        if self.owner != owner {
            self.setup_attempted.clear();
            self.cell_info_blocked.clear();
            self.pending = None;
        }
        self.owner = owner;
        self.objects.clear();
        self.snapshot_position = Sequence::default();
        if !self.owner.is_empty() {
            let reply = match conn.call_method(Some(self.owner.as_str()), ROOT, Some(OBJ), "GetManagedObjects", &()) {
                Ok(reply) => reply,
                // The service can go away between the owner signal and this snapshot; the next signal resyncs it.
                Err(Error::MethodError(e, _, _))
                    if matches!(e.as_str(), "org.freedesktop.DBus.Error.NameHasNoOwner" | "org.freedesktop.DBus.Error.ServiceUnknown") =>
                {
                    return Ok(());
                }
                Err(e) => return Err(e),
            };
            self.snapshot_position = reply.recv_position();
            let objects: HashMap<OwnedObjectPath, Ifaces> = reply.body().deserialize()?;
            self.objects = objects.into_iter().map(|(p, i)| (p.to_string(), i)).collect();
            let present = |p: &String| self.objects.get(p).is_some_and(|i| i.contains_key(MODEM));
            self.setup_attempted.retain(present);
            self.cell_info_blocked.retain(present);
        }
        Ok(())
    }

    fn message(&mut self, conn: &Connection, msg: Message, tx: &Sender<DeskMsg>) -> zbus::Result<bool> {
        let h = msg.header();
        if let Some(serial) = h.reply_serial() {
            if self.pending.as_ref().is_some_and(|p| p.serial == serial) {
                self.cell_info(&msg);
                return Ok(self.update(tx));
            }
            if self.setup_pending.remove(&serial).is_some() && msg.message_type() == Type::Error {
                eprintln!("rusty-island: ModemManager Signal.Setup: {}", Error::from(msg));
            }
            return Ok(true);
        }
        if msg.message_type() != Type::Signal {
            return Ok(true);
        }
        if h.sender().is_some_and(|s| s.as_str() == BUS)
            && h.interface().is_some_and(|i| i.as_str() == BUS)
            && h.member().is_some_and(|m| m.as_str() == "NameOwnerChanged")
            && msg.recv_position() > self.owner_position
            && let Ok((name, _, owner)) = msg.body().deserialize::<(String, String, String)>()
            && name == NAME
        {
            self.lost_view();
            if !self.publish(tx, None) {
                return Ok(false);
            }
            self.snapshot(conn, owner)?;
        } else if h.sender().is_some_and(|s| s.as_str() == self.owner) && msg.recv_position() > self.snapshot_position {
            if !self.object_change(conn, &msg) {
                return Ok(true);
            }
        } else {
            return Ok(true);
        }
        Ok(self.update(tx))
    }

    fn object_change(&mut self, conn: &Connection, msg: &Message) -> bool {
        let h = msg.header();
        let path = h.path().map_or("", |p| p.as_str());
        let iface = h.interface().map_or("", |i| i.as_str());
        let member = h.member().map_or("", |m| m.as_str());
        match (path, iface, member) {
            (ROOT, OBJ, "InterfacesAdded") => {
                if let Ok((p, ifaces)) = msg.body().deserialize::<(OwnedObjectPath, Ifaces)>() {
                    self.objects.entry(p.to_string()).or_default().extend(ifaces);
                    return true;
                }
            }
            (ROOT, OBJ, "InterfacesRemoved") => {
                if let Ok((p, ifaces)) = msg.body().deserialize::<(OwnedObjectPath, Vec<String>)>()
                    && let Some(obj) = self.objects.get_mut(p.as_str())
                {
                    for iface in ifaces {
                        obj.remove(&iface);
                        if iface == MODEM {
                            self.setup_attempted.remove(p.as_str());
                            self.cell_info_blocked.remove(p.as_str());
                            if let Some(req) = &mut self.pending
                                && req.object.as_deref() == Some(p.as_str())
                            {
                                req.object = None;
                            }
                        }
                    }
                    if obj.is_empty() {
                        self.objects.remove(p.as_str());
                    }
                    return true;
                }
            }
            (_, PROPS, "PropertiesChanged") => {
                if let Ok((iface, mut changed, invalidated)) = msg.body().deserialize::<(String, Props, Vec<String>)>()
                    && matches!(iface.as_str(), MODEM | GPP | SIGNAL)
                    && let Some(props) = self.objects.get_mut(path).and_then(|o| o.get_mut(&iface))
                {
                    changed.retain(|k, _| watched(&iface, k));
                    let mut dirty = !changed.is_empty();
                    props.extend(changed);
                    for k in invalidated.into_iter().filter(|k| watched(&iface, k)) {
                        dirty = true;
                        props.remove(&k);
                        if let Ok(reply) = conn.call_method(Some(self.owner.as_str()), path, Some(PROPS), "Get", &(&iface, &k))
                            && let Ok(value) = reply.body().deserialize::<OwnedValue>()
                        {
                            props.insert(k, value);
                        }
                    }
                    return dirty;
                }
            }
            _ => {}
        }
        false
    }

    fn update(&mut self, tx: &Sender<DeskMsg>) -> bool {
        // Keep the selected modem while it remains visible; another modem must not inherit its open view.
        if self.active.as_ref().is_some_and(|p| self.objects.get(p).is_none_or(|obj| !visible(obj))) {
            self.lost_view();
            if !self.publish(tx, None) {
                return false;
            }
        }
        if self.active.is_none() {
            self.active = self.objects.iter().find_map(|(p, i)| visible(i).then(|| p.clone()));
        }
        let Some(p) = self.active.as_ref() else { return true };
        let mut cell = cell(&self.objects[p]);
        if self.last.as_ref().is_some_and(|last| last.tech != cell.tech || last.state != cell.state || last.operator != cell.operator) {
            self.invalidate_data();
        }
        (cell.pci, cell.arfcn, cell.tac) = (self.ids.pci, self.ids.arfcn, self.ids.tac);
        self.publish(tx, Some(cell))
    }

    fn publish(&mut self, tx: &Sender<DeskMsg>, cell: Option<Cell>) -> bool {
        if self.last != cell {
            if tx.send(DeskMsg::Cell(cell.clone())).is_err() {
                return false;
            }
            self.last = cell;
        }
        true
    }

    fn lost_view(&mut self) {
        self.active = None;
        self.set_shown(false);
    }

    fn set_shown(&mut self, shown: bool) {
        if self.next_poll.is_some() != shown {
            self.next_poll = shown.then(Instant::now);
            self.invalidate_data();
        }
    }

    fn invalidate_data(&mut self) {
        self.ids = CellIds::default();
        self.data_epoch += 1;
    }

    fn deadline(&self) -> Option<Instant> {
        let cell = if let Some(req) = &self.pending {
            req.deadline
        } else {
            self.next_poll.filter(|_| self.active.as_ref().is_some_and(|p| !self.cell_info_blocked.contains(p)))
        };
        cell.into_iter().chain(self.setup_pending.values().copied()).min()
    }

    fn poll(&mut self, conn: &Connection, tx: &Sender<DeskMsg>) -> zbus::Result<bool> {
        let now = Instant::now();
        self.setup_pending.retain(|_, deadline| {
            if *deadline <= now {
                eprintln!("rusty-island: ModemManager Signal.Setup timed out");
                false
            } else {
                true
            }
        });
        if let Some(req) = &mut self.pending
            && req.deadline.is_some_and(|deadline| deadline <= now)
        {
            req.deadline = None;
            if req.data_epoch == self.data_epoch && self.ids != CellIds::default() {
                self.ids = CellIds::default();
                if !self.update(tx) {
                    return Ok(false);
                }
            }
        }
        let Some(path) = &self.active else { return Ok(true) };
        if self.pending.is_none() && self.next_poll.is_some_and(|d| d <= now) && !self.cell_info_blocked.contains(path) {
            let call = Message::method_call(path.as_str(), "GetCellInfo")?.destination(self.owner.as_str())?.interface(MODEM)?.build(&())?;
            conn.send(&call)?;
            self.pending = Some(Pending {
                serial: call.primary_header().serial_num(),
                object: Some(path.clone()),
                data_epoch: self.data_epoch,
                deadline: Some(now + TIMEOUT),
            });
            self.next_poll = Some(now + POLL);
        }
        let rate = self.objects[path].get(SIGNAL).and_then(|props| get(props, "Rate"));
        if should_setup(rate) && !self.setup_attempted.contains(path) {
            let call = Message::method_call(path.as_str(), "Setup")?.destination(self.owner.as_str())?.interface(SIGNAL)?.build(&(5_u32,))?;
            conn.send(&call)?;
            self.setup_attempted.insert(path.clone());
            self.setup_pending.insert(call.primary_header().serial_num(), now + TIMEOUT);
        }
        Ok(true)
    }

    fn cell_info(&mut self, msg: &Message) {
        let req = self.pending.take().unwrap();
        let h = msg.header();
        let sender = h.sender().map_or("", |s| s.as_str());
        if sender != self.owner && sender != BUS {
            self.pending = Some(req);
            return;
        }
        if h.error_name().is_some_and(|e| matches!(e.as_str().rsplit('.').next(), Some("AccessDenied" | "NotSupported" | "Unsupported" | "Unauthorized")))
            && let Some(path) = req.object
        {
            self.cell_info_blocked.insert(path);
        }
        if req.data_epoch == self.data_epoch && req.deadline.is_some() {
            let tech = self.last.as_ref().and_then(|c| c.tech);
            self.ids = if msg.message_type() == Type::MethodReturn {
                msg.body().deserialize::<Vec<Props>>().ok().map_or_else(CellIds::default, |cells| serving_cell(&cells, tech))
            } else {
                CellIds::default()
            };
        }
    }
}

/// Only invalidate-and-reread properties the two views use. In particular, no value is not a zero rate.
fn watched(iface: &str, key: &str) -> bool {
    match iface {
        MODEM => matches!(key, "State" | "PowerState" | "AccessTechnologies" | "SignalQuality"),
        GPP => matches!(key, "RegistrationState" | "OperatorName" | "OperatorCode"),
        SIGNAL => matches!(key, "Rate" | "Lte" | "Nr5g"),
        _ => false,
    }
}

fn get<'a, T: TryFrom<&'a OwnedValue>>(props: &'a Props, key: &str) -> Option<T> {
    props.get(key)?.try_into().ok()
}

fn visible(i: &Ifaces) -> bool {
    i.get(MODEM).is_some_and(|m| get::<i32>(m, "State").is_some_and(|s| s >= 6) && get::<u32>(m, "PowerState") == Some(3))
}

fn should_setup(rate: Option<u32>) -> bool {
    rate == Some(0)
}

fn cell(i: &Ifaces) -> Cell {
    let m = &i[MODEM];
    let tech = CellTech::from_mask(get(m, "AccessTechnologies").unwrap_or(0));
    let quality = get::<&Structure>(m, "SignalQuality").and_then(|s| match s.fields() {
        [Value::U32(q), Value::Bool(recent)] => Cell::recent_quality(*q, *recent),
        _ => None,
    });
    let (state, operator) = i.get(GPP).map_or((CellState::Unknown, ""), |p| {
        let state = get::<u32>(p, "RegistrationState").map_or(CellState::Unknown, CellState::from);
        let text = |key| get::<&str>(p, key).map(str::trim).filter(|s| !s.is_empty());
        (state, text("OperatorName").or_else(|| text("OperatorCode")).unwrap_or_default())
    });
    let signal = i.get(SIGNAL).and_then(|p| match tech {
        Some(CellTech::Nr5g) => get::<&Dict>(p, "Nr5g"),
        Some(CellTech::Lte) => get::<&Dict>(p, "Lte"),
        _ => None,
    });
    let metric = |key| {
        let v = signal?.get::<_, f64>(&key).ok().flatten()? as f32;
        v.is_finite().then_some(v)
    };
    let mut cell = Cell { state, tech, operator: operator.into(), quality, ..Cell::default() };
    if state.registered() {
        (cell.rsrp, cell.sinr, cell.rsrq) = (metric("rsrp"), metric("snr"), metric("rsrq"));
    }
    cell
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct CellIds {
    pci: Option<u32>,
    arfcn: Option<u32>,
    tac: Option<u32>,
}

/// The first serving cell of the shown RAT. `cell-type` is ModemManager's `MMCellType` (LTE 5, 5GNR 6).
fn serving_cell(cells: &[Props], tech: Option<CellTech>) -> CellIds {
    let (cell_type, channel) = match tech {
        Some(CellTech::Lte) => (5_u32, "earfcn"),
        Some(CellTech::Nr5g) => (6_u32, "nrarfcn"),
        _ => return CellIds::default(),
    };
    let Some(c) = cells.iter().find(|c| get(c, "serving") == Some(true) && get(c, "cell-type") == Some(cell_type)) else {
        return CellIds::default();
    };
    let hex = |key| u32::from_str_radix(get::<&str>(c, key)?, 16).ok();
    CellIds { pci: hex("physical-ci"), arfcn: get(c, channel), tac: hex("tac") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(serving: bool, kind: u32, pci: &str, tac: &str) -> Props {
        [
            ("serving".into(), serving.into()),
            ("cell-type".into(), kind.into()),
            ("physical-ci".into(), OwnedValue::try_from(Value::from(pci)).unwrap()),
            ("tac".into(), OwnedValue::try_from(Value::from(tac)).unwrap()),
            ("earfcn".into(), 1800_u32.into()),
            ("nrarfcn".into(), 636_666_u32.into()),
        ]
        .into()
    }

    #[test]
    fn modem_decodes_lte_and_nr_snr_and_keeps_idle_signal_blank() {
        let q = OwnedValue::try_from(Value::new((64_u32, false))).unwrap();
        let signal = |snr: f64| Props::from([("rsrp".into(), (-99_f64).into()), ("snr".into(), snr.into()), ("rsrq".into(), (-8_f64).into())]);
        let mut modem = Ifaces::from([
            (
                MODEM.into(),
                Props::from([
                    ("State".into(), 6_i32.into()),
                    ("PowerState".into(), 3_u32.into()),
                    ("AccessTechnologies".into(), (1_u32 << 14).into()),
                    ("SignalQuality".into(), q),
                ]),
            ),
            (GPP.into(), Props::from([("RegistrationState".into(), 1_u32.into())])),
            (SIGNAL.into(), Props::from([("Lte".into(), signal(5.0).into()), ("Nr5g".into(), signal(13.0).into())])),
        ]);
        assert!(visible(&modem));
        let lte = cell(&modem);
        assert_eq!((lte.quality, lte.rsrp, lte.sinr, lte.rsrq), (None, Some(-99.0), Some(5.0), Some(-8.0)));
        modem.get_mut(MODEM).unwrap().insert("SignalQuality".into(), OwnedValue::try_from(Value::new((64_u32, true))).unwrap());
        assert_eq!(cell(&modem).quality, Some(64));
        modem.get_mut(MODEM).unwrap().insert("AccessTechnologies".into(), ((1_u32 << 14) | (1_u32 << 15)).into());
        assert_eq!(cell(&modem).sinr, Some(13.0));
        modem.get_mut(GPP).unwrap().insert("RegistrationState".into(), 0_u32.into());
        let idle = cell(&modem);
        assert_eq!((idle.state, idle.rsrp, idle.sinr, idle.rsrq), (CellState::Idle, None, None, None));
        modem.get_mut(MODEM).unwrap().insert("PowerState".into(), 2_u32.into());
        assert!(!visible(&modem));
    }

    #[test]
    fn serving_cell_skips_neighbours_and_other_rats_and_parses_hex_pci_and_tac() {
        let cells = [info(false, 5, "a", "b"), info(true, 6, "c", "d"), info(true, 5, "10", "1f"), info(true, 5, "20", "2f")];
        assert_eq!(serving_cell(&cells, Some(CellTech::Lte)), CellIds { pci: Some(16), arfcn: Some(1800), tac: Some(31) });
        assert_eq!(serving_cell(&cells, Some(CellTech::Nr5g)), CellIds { pci: Some(12), arfcn: Some(636_666), tac: Some(13) });
        assert_eq!(serving_cell(&cells[..2], Some(CellTech::Lte)), CellIds::default());
    }

    #[test]
    fn signal_setup_requires_a_known_zero_rate() {
        assert!(!should_setup(None));
        assert!(!should_setup(get(&Props::from([("Rate".into(), false.into())]), "Rate")));
        assert!(!should_setup(Some(5)));
        assert!(should_setup(Some(0)));
    }
}
