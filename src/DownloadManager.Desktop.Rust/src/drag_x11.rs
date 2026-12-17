//! Copy-only XDND source. X11 gives the client receiving ButtonPress (winit)
//! an implicit pointer grab. A second connection cannot take that grab; leave
//! it alone so winit sees ButtonRelease and sample the root pointer here.
//! All events we consume belong to our own connection and hidden source.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    fs::{File, OpenOptions},
    os::fd::AsRawFd,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use x11rb::{
    CURRENT_TIME, NONE,
    connection::Connection,
    protocol::{Event, xproto::*},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(crate) fn begin(window: &impl HasWindowHandle, path: &str) -> bool {
    let parent = match window.window_handle().map(|w| w.as_raw()) {
        Ok(RawWindowHandle::Xlib(w)) => w.window as Window,
        Ok(RawWindowHandle::Xcb(w)) => w.window.get(),
        _ => return false,
    };
    let path = path.to_owned();
    // Bound startup even on a stalled DISPLAY or network mount. The rendezvous
    // prevents a late worker from dragging after the caller chose the fallback.
    let until = Instant::now() + Duration::from_millis(40);
    let (ready, started) = mpsc::sync_channel(0);
    thread::Builder::new()
        .name("inbound-xdnd".into())
        .spawn(move || {
            if let Ok(source) = Source::start(parent, &path, until)
                && ready.send(()).is_ok()
            {
                let _ = source.run();
            }
        })
        .is_ok()
        && started
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .is_ok()
}

struct Payload<'a> {
    path: &'a str,
    // Pin the inode, including across unlink/recreate. Never open a FIFO or
    // follow a substituted final symlink.
    file: File,
    uri: Vec<u8>,
}

impl<'a> Payload<'a> {
    fn new(path: &'a str) -> Result<Self> {
        if !Path::new(path).is_absolute() {
            return Err("relative file path".into());
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
            .open(path)?;
        let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: the descriptor stays open and fstatfs writes fs on success.
        if unsafe { libc::fstatfs(file.as_raw_fd(), fs.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        // SAFETY: fstatfs succeeded. Match local intake's filesystem policy.
        if !crate::intake::local_fs(unsafe { fs.assume_init().f_type as u32 }) {
            return Err("unsupported file system".into());
        }
        let mut uri = b"file://".to_vec();
        const HEX: &[u8] = b"0123456789ABCDEF";
        for b in path.bytes() {
            if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
                uri.push(b);
            } else {
                uri.extend([b'%', HEX[(b >> 4) as usize], HEX[(b & 15) as usize]]);
            }
        }
        uri.extend(b"\r\n");
        let payload = Self { path, file, uri };
        if !payload.current() {
            return Err("not a local regular file".into());
        }
        Ok(payload)
    }

    fn current(&self) -> bool {
        let Ok(original) = self.file.metadata() else {
            return false;
        };
        original.nlink() == 1
            && std::fs::canonicalize(self.path).is_ok_and(|p| p.as_os_str() == self.path)
            && std::fs::symlink_metadata(self.path).is_ok_and(|m| {
                m.is_file() && (m.dev(), m.ino()) == (original.dev(), original.ino())
            })
    }
}

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        XdndAware, XdndProxy, XdndSelection, XdndActionList, XdndActionCopy,
        XdndEnter, XdndPosition, XdndStatus, XdndLeave, XdndDrop, XdndFinished,
        TARGETS, TIMESTAMP, uri: b"text/uri-list",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    window: Window,
    receiver: Window,
    version: u32,
}

#[derive(Default)]
struct Offer {
    sent: Option<u32>,
    waiting: bool,
    accepted: bool,
}

impl Offer {
    // XDND allows only one unanswered Position. Never reuse acceptance for
    // another location when motion outruns the recipient's replies.
    fn position(&mut self, xy: u32) -> bool {
        if self.waiting || self.sent == Some(xy) {
            return false;
        }
        self.sent = Some(xy);
        self.waiting = true;
        self.accepted = false;
        true
    }

    fn status(&mut self, data: [u32; 5], target: Window, copy: Atom) {
        if self.waiting && data[0] == target {
            self.waiting = false;
            self.accepted = data[1] & 1 != 0 && data[4] == copy;
        }
    }
}

struct Source<'a> {
    c: RustConnection,
    a: Atoms,
    parent: Window,
    root: Window,
    id: Window,
    time: Timestamp,
    escape: Vec<Keycode>,
    payload: Payload<'a>,
}

impl<'a> Source<'a> {
    fn start(parent: Window, path: &'a str, until: Instant) -> Result<Self> {
        let payload = Payload::new(path)?;
        let (c, _) = x11rb::connect(None)?;
        let root = c.get_geometry(parent)?.reply()?.root;
        let a = Atoms::new(&c)?.reply()?;
        let id = c.generate_id()?;
        c.create_window(
            0,
            id,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            NONE,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?
        .check()?;
        c.change_window_attributes(
            parent,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
        )?
        .check()?;
        // The property event gives us a real X server timestamp.
        c.change_property32(
            PropMode::REPLACE,
            id,
            a.XdndActionList,
            AtomEnum::ATOM,
            &[a.XdndActionCopy],
        )?
        .check()?;
        let Event::PropertyNotify(event) = c.poll_for_event()?.ok_or("no X timestamp")? else {
            return Err("source window changed".into());
        };
        let time = event.time;
        let first = c.setup().min_keycode;
        let map = c
            .get_keyboard_mapping(first, c.setup().max_keycode - first + 1)?
            .reply()?;
        let escape: Vec<_> = map
            .keysyms
            .chunks_exact(usize::from(map.keysyms_per_keycode).max(1))
            .enumerate()
            .filter(|(_, keys)| keys.contains(&0xff1b))
            .map(|(i, _)| first + i as u8)
            .collect();
        if escape.is_empty() || c.get_selection_owner(a.XdndSelection)?.reply()?.owner != NONE {
            return Err("drag unavailable".into());
        }
        if Instant::now() >= until {
            return Err("startup timed out".into());
        }
        // Dropping this connection releases the grab on every error path.
        if c.grab_keyboard(
            false,
            parent,
            CURRENT_TIME,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
        )?
        .reply()?
        .status
            != GrabStatus::SUCCESS
        {
            return Err("keyboard busy".into());
        }
        if !c
            .query_pointer(root)?
            .reply()?
            .mask
            .contains(KeyButMask::BUTTON1)
        {
            return Err("button released".into());
        }
        c.set_selection_owner(id, a.XdndSelection, time)?.check()?;
        if c.get_selection_owner(a.XdndSelection)?.reply()?.owner != id {
            return Err("selection unavailable".into());
        }
        Ok(Self {
            c,
            a,
            parent,
            root,
            id,
            time,
            escape,
            payload,
        })
    }

    fn property(&self, w: Window, atom: Atom, ty: AtomEnum) -> Result<Option<u32>> {
        let reply = self.c.get_property(false, w, atom, ty, 0, 1)?.reply()?;
        Ok(reply.value32().and_then(|mut values| values.next()))
    }

    fn target(&self, mut w: Window, x: i16, y: i16) -> Result<Option<Target>> {
        // Descend through window manager frames at the sampled coordinates.
        for _ in 0..32 {
            if w == NONE || w == self.parent {
                break;
            }
            let receiver = match self.property(w, self.a.XdndProxy, AtomEnum::WINDOW)? {
                Some(p)
                    if p != NONE
                        && self.property(p, self.a.XdndProxy, AtomEnum::WINDOW)? == Some(p) =>
                {
                    p
                }
                _ => w,
            };
            if let Some(version) = self.property(receiver, self.a.XdndAware, AtomEnum::ATOM)?
                && version >= 3
            {
                return Ok(Some(Target {
                    window: w,
                    receiver,
                    version: version.min(5),
                }));
            }
            w = self
                .c
                .translate_coordinates(self.root, w, x, y)?
                .reply()?
                .child;
        }
        Ok(None)
    }

    fn send(&self, t: Target, kind: Atom, fields: [u32; 4]) -> Result<()> {
        let [b, c, d, e] = fields;
        let msg = ClientMessageEvent::new(32, t.window, kind, [self.id, b, c, d, e]);
        self.c
            .send_event(false, t.receiver, EventMask::NO_EVENT, msg)?;
        self.c.flush()?;
        Ok(())
    }

    fn selection(&self, req: SelectionRequestEvent, offering: bool) -> Result<()> {
        let a = self.a;
        let mut prop = if req.property == NONE {
            req.target
        } else {
            req.property
        };
        if req.target == a.TARGETS {
            self.c
                .change_property32(
                    PropMode::REPLACE,
                    req.requestor,
                    prop,
                    AtomEnum::ATOM,
                    &[a.TARGETS, a.TIMESTAMP, a.uri],
                )?
                .check()?;
        } else if req.target == a.TIMESTAMP {
            self.c
                .change_property32(
                    PropMode::REPLACE,
                    req.requestor,
                    prop,
                    AtomEnum::INTEGER,
                    &[self.time],
                )?
                .check()?;
        } else if offering && req.target == a.uri && self.payload.current() {
            // Some toolkits inspect the offered URI before sending Status.
            self.c
                .change_property8(
                    PropMode::REPLACE,
                    req.requestor,
                    prop,
                    a.uri,
                    &self.payload.uri,
                )?
                .check()?;
        } else {
            prop = NONE;
        }
        let reply = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: req.time,
            requestor: req.requestor,
            selection: req.selection,
            target: req.target,
            property: prop,
        };
        self.c
            .send_event(false, req.requestor, EventMask::NO_EVENT, reply)?;
        self.c.flush()?;
        Ok(())
    }

    fn run(&self) -> Result<()> {
        let a = self.a;
        let mut target: Option<Target> = None;
        let mut offer = Offer::default();
        let mut release = None;
        let mut dropped = false;
        let mut deadline = Instant::now() + Duration::from_secs(60);
        'drag: while Instant::now() < deadline {
            for _ in 0..64 {
                let Some(event) = self.c.poll_for_event()? else {
                    break;
                };
                match event {
                    Event::KeyPress(k) if self.escape.contains(&k.detail) => break 'drag,
                    Event::SelectionClear(_)
                    | Event::DestroyNotify(_)
                    | Event::UnmapNotify(_)
                    | Event::Error(_) => break 'drag,
                    Event::SelectionRequest(r)
                        if r.owner == self.id && r.selection == a.XdndSelection =>
                    {
                        self.selection(r, target.is_some())?;
                    }
                    Event::ClientMessage(m) if m.window == self.id && m.format == 32 => {
                        let Some(t) = target else { continue };
                        let data = m.data.as_data32();
                        if m.type_ == a.XdndStatus && !dropped {
                            offer.status(data, t.window, a.XdndActionCopy);
                        } else if dropped && m.type_ == a.XdndFinished && data[0] == t.window {
                            // Even a dishonest Move reply never causes a deletion.
                            return Ok(());
                        }
                    }
                    _ => {}
                }
            }
            if !dropped {
                let xy = if let Some(xy) = release {
                    xy
                } else {
                    let p = self.c.query_pointer(self.root)?.reply()?;
                    if !p.same_screen || p.mask.contains(KeyButMask::BUTTON3) {
                        break;
                    }
                    let xy = ((p.root_x as u16 as u32) << 16) | p.root_y as u16 as u32;
                    let next = self.target(p.child, p.root_x, p.root_y)?;
                    if !p.mask.contains(KeyButMask::BUTTON1) {
                        self.c.ungrab_keyboard(CURRENT_TIME)?.check()?;
                        // Never enter a new destination after release.
                        if next.is_none() || next != target {
                            break;
                        }
                        release = Some(xy);
                        deadline = Instant::now() + Duration::from_millis(500);
                        // Drain any Escape queued before the ungrab round trip.
                        continue;
                    }
                    if next != target {
                        if let Some(t) = target {
                            self.send(t, a.XdndLeave, [0; 4])?;
                        }
                        target = next;
                        offer = Offer::default();
                        if let Some(t) = target {
                            self.send(t, a.XdndEnter, [t.version << 24, a.uri, 0, 0])?;
                        }
                    }
                    xy
                };
                if let Some(t) = target {
                    if offer.position(xy) {
                        self.send(t, a.XdndPosition, [0, xy, self.time, a.XdndActionCopy])?;
                    } else if release.is_some() && !offer.waiting {
                        if !offer.accepted
                            || !self.payload.current()
                            || self.c.get_selection_owner(a.XdndSelection)?.reply()?.owner
                                != self.id
                        {
                            break;
                        }
                        self.send(t, a.XdndDrop, [0, self.time, 0, 0])?;
                        dropped = true;
                        deadline = Instant::now() + Duration::from_secs(5);
                    }
                }
            }
            thread::sleep(Duration::from_millis(8));
        }
        if !dropped && let Some(t) = target {
            self.send(t, a.XdndLeave, [0; 4])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn exact_uri_and_replacement_guard() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&root).unwrap();
        let path = root.join("a #?%\r\nü.txt");
        let name = path.to_str().unwrap();
        fs::write(&path, b"one").unwrap();
        let payload = Payload::new(name).unwrap();
        assert!(payload.uri.starts_with(b"file:///"));
        assert!(payload.uri.ends_with(b"/a%20%23%3F%25%0D%0A%C3%BC.txt\r\n"));
        assert!(payload.current());
        let link = root.join("link");
        fs::hard_link(&path, &link).unwrap();
        assert!(!payload.current());
        assert!(Payload::new(name).is_err());
        fs::remove_file(&link).unwrap();
        symlink(&root, &link).unwrap();
        assert!(Payload::new(link.join(path.file_name().unwrap()).to_str().unwrap()).is_err());
        fs::remove_file(&link).unwrap();
        let old = root.join("old");
        fs::rename(&path, &old).unwrap();
        assert!(!payload.current());
        symlink(&old, &path).unwrap();
        assert!(!payload.current());
        assert!(Payload::new(name).is_err());
        fs::remove_file(&path).unwrap();
        fs::write(&path, b"one").unwrap();
        assert!(!payload.current());
        assert!(Payload::new(root.to_str().unwrap()).is_err());
        assert!(Payload::new("relative").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_matching_affirmative_copy_status_accepts() {
        let mut offer = Offer::default();
        assert!(offer.position(20));
        offer.status([3, 1, 0, 0, 42], 2, 42);
        assert!(offer.waiting && !offer.accepted);
        offer.status([2, 1, 0, 0, 43], 2, 42);
        assert!(!offer.waiting && !offer.accepted);
        assert!(offer.position(21));
        offer.status([2, 2, 0, 0, 42], 2, 42);
        assert!(!offer.accepted);
        assert!(offer.position(22));
        offer.status([2, 3, 0, 0, 42], 2, 42);
        assert!(offer.accepted);
    }

    #[test]
    fn final_position_requires_its_own_acknowledgement() {
        let mut offer = Offer::default();
        assert!(offer.position(1));
        assert!(!offer.position(2));
        offer.status([3, 1, 0, 0, 4], 3, 4);
        assert!(offer.position(2));
        assert!(offer.waiting && !offer.accepted);
        offer.status([3, 1, 0, 0, 4], 3, 4);
        assert!(!offer.position(2));
        assert!(!offer.waiting && offer.accepted);
    }
}
