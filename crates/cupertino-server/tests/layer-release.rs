//! What a client's surfaces hold goes with them: a window with layers (`cupertino_layers_v1`) of shm content, a popup
//! with a presentation, a synchronized subsurface whose commit waits for its parent, the pointer's and the keyboard's
//! focus and an activation token made for the window, all drawn by the headless compositor, leave no mapping and no
//! descriptor of the client's pools in the server once the client destroys them, or once it disconnects; and the server
//! then holds none of their surfaces, but for the one an activation token was made for, which the token keeps.
//!
//! The server runs in this process, so its maps and descriptors are this process's: each test names its pools with a
//! name of its own, and the client closes its descriptor once it made a pool and never maps it, so every map and
//! descriptor of that name is the server's.

use std::any::Any;
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use cupertino_assets::Assets;
use cupertino_protocols::client::layers::cupertino_layer_v1::{self, CupertinoLayerV1};
use cupertino_protocols::client::layers::cupertino_layers_v1::CupertinoLayersV1;
use cupertino_server::state::{insert_client, ClientState};
use cupertino_server::{Config, Cupertino};
use smithay::reexports::calloop::EventLoop;
use smithay::reexports::wayland_protocols::xdg::activation::v1::client::{
    xdg_activation_token_v1, xdg_activation_v1,
};
use smithay::reexports::wayland_protocols::xdg::shell::client::{
    xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base,
};
use smithay::reexports::wayland_server::{Display, Resource};
use smithay::utils::Point;
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_subcompositor, wl_subsurface,
    wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};

/// The compositor's clock when a rig starts, in seconds: the tests move it themselves.
const START: f64 = 100.0;
/// How far the clock moves on for what a commit started to end, in seconds.
const SETTLE: f64 = 2.0;
/// How long a test waits for the server to let a pool go: Smithay unmaps a pool on a thread of its own, after the turn
/// that dropped its last buffer.
const UNMAP_WAIT: Duration = Duration::from_secs(5);
/// The layers the window holds: more than one, so each of them is let go, not only the last.
const LAYERS: usize = 3;
/// The version of `cupertino_layers_v1` from which a popup may have a presentation.
const POPUP_PRESENTATION: u32 = 3;
/// The size of the window, of each layer, the popup and the subsurface, in points.
const SIZE: (i32, i32) = (120, 80);

#[derive(Default)]
struct Client {
    compositor: Option<wl_compositor::WlCompositor>,
    subcompositor: Option<wl_subcompositor::WlSubcompositor>,
    shm: Option<wl_shm::WlShm>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    layers: Option<CupertinoLayersV1>,
    activation: Option<xdg_activation_v1::XdgActivationV1>,
    configured: bool,
    token: Option<String>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Client {
    fn event(
        state: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => state.compositor = Some(reg.bind(name, 4, qh, ())),
                "wl_subcompositor" => state.subcompositor = Some(reg.bind(name, 1, qh, ())),
                "wl_shm" => state.shm = Some(reg.bind(name, 1, qh, ())),
                "xdg_wm_base" => state.wm_base = Some(reg.bind(name, 1, qh, ())),
                "cupertino_layers_v1" => {
                    state.layers = Some(reg.bind(name, POPUP_PRESENTATION, qh, ()))
                }
                "xdg_activation_v1" => state.activation = Some(reg.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Client {
    fn event(
        _: &mut Self,
        base: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for Client {
    fn event(
        state: &mut Self,
        surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            state.configured = true;
        }
    }
}

impl Dispatch<xdg_activation_token_v1::XdgActivationTokenV1, ()> for Client {
    fn event(
        state: &mut Self,
        _: &xdg_activation_token_v1::XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            state.token = Some(token);
        }
    }
}

wayland_client::delegate_noop!(Client: ignore xdg_toplevel::XdgToplevel);
wayland_client::delegate_noop!(Client: ignore xdg_popup::XdgPopup);
wayland_client::delegate_noop!(Client: ignore xdg_positioner::XdgPositioner);
wayland_client::delegate_noop!(Client: ignore xdg_activation_v1::XdgActivationV1);
wayland_client::delegate_noop!(Client: ignore wl_compositor::WlCompositor);
wayland_client::delegate_noop!(Client: ignore wl_subcompositor::WlSubcompositor);
wayland_client::delegate_noop!(Client: ignore wl_subsurface::WlSubsurface);
wayland_client::delegate_noop!(Client: ignore wl_surface::WlSurface);
wayland_client::delegate_noop!(Client: ignore wl_shm::WlShm);
wayland_client::delegate_noop!(Client: ignore wl_shm_pool::WlShmPool);
wayland_client::delegate_noop!(Client: ignore wl_buffer::WlBuffer);
wayland_client::delegate_noop!(Client: ignore CupertinoLayersV1);

impl Dispatch<CupertinoLayerV1, ()> for Client {
    fn event(
        _: &mut Self,
        _: &CupertinoLayerV1,
        _: cupertino_layer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// The server's maps and open descriptors of memory files named `tag`.
fn counted(tag: &str) -> (usize, usize) {
    let name = format!("/memfd:{tag} (deleted)");
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    let mapped = maps.lines().filter(|l| l.ends_with(&name)).count();
    let fds = std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|e| std::fs::read_link(e.ok()?.path()).ok())
        .filter(|target| target.to_string_lossy() == name[..])
        .count();
    (mapped, fds)
}

/// The counts once they are back at `start`, or as they are after [`UNMAP_WAIT`].
fn settled(tag: &str, start: (usize, usize)) -> (usize, usize) {
    let deadline = Instant::now() + UNMAP_WAIT;
    loop {
        let now = counted(tag);
        if now == start || Instant::now() >= deadline {
            return now;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A `SIZE` ARGB8888 buffer of a grey, in a pool of its own in a memory file named `tag`, as the toolkit makes one:
/// the pool is destroyed and the descriptor closed at once, the buffer living on.
fn shm_buffer(shm: &wl_shm::WlShm, qh: &QueueHandle<Client>, tag: &str) -> wl_buffer::WlBuffer {
    let (width, height) = SIZE;
    let fd = rustix::fs::memfd_create(tag, rustix::fs::MemfdFlags::CLOEXEC).unwrap();
    let mut file = std::fs::File::from(fd);
    file.write_all(&vec![128; (width * height * 4) as usize])
        .unwrap();
    let pool = shm.create_pool(file.as_fd(), width * height * 4, qh, ());
    let buffer = pool.create_buffer(
        0,
        width,
        height,
        width * 4,
        wl_shm::Format::Argb8888,
        qh,
        (),
    );
    pool.destroy();
    buffer
}

/// What a scene holds besides its window and layers.
#[derive(Clone, Copy, Default)]
struct Extras {
    /// A popup of the window with a presentation.
    popup: bool,
    /// A synchronized subsurface of the window with a commit waiting for the window's next one.
    subsurface: bool,
    /// The pointer over the window, which has the keyboard.
    pointer: bool,
    /// An activation token made for the window.
    token: bool,
}

/// A window with its layers and extras, and every object of the client, newest last: destroying them in reverse
/// order destroys each before what it depends on.
struct Scene {
    objects: Vec<Box<dyn Fn()>>,
}

impl Scene {
    fn destroy(self) {
        for destroy in self.objects.iter().rev() {
            destroy();
        }
    }
}

/// `destroy` of `object`, kept for the end of the scene.
fn keep<P: Proxy + 'static>(objects: &mut Vec<Box<dyn Fn()>>, object: &P, destroy: fn(&P)) {
    let object = object.clone();
    objects.push(Box::new(move || destroy(&object)));
}

/// The headless compositor drawing one output, and one client of it.
struct Rig {
    event_loop: EventLoop<'static, Cupertino>,
    state: Cupertino,
    conn: Option<(Connection, EventQueue<Client>)>,
    client: Client,
}

impl Rig {
    fn new() -> Rig {
        // the software rasteriser, as the program tests run the headless server
        std::env::set_var("LIBGL_ALWAYS_SOFTWARE", "1");
        let event_loop: EventLoop<'static, Cupertino> = EventLoop::try_new().unwrap();
        let display: Display<Cupertino> = Display::new().unwrap();
        let mut state = Cupertino::new(
            display,
            event_loop.handle(),
            event_loop.get_signal(),
            Config::default(),
            false,
            &Assets::builtin(),
        )
        .unwrap();
        cupertino_server::backend::headless::init(&mut state, (800, 600), 1.0)
            .expect("an offscreen renderer");
        state.fixed_time = Some(START);
        let (ours, theirs) = UnixStream::pair().unwrap();
        insert_client(&state.display_handle, ours, ClientState::default()).unwrap();
        let conn = Connection::from_socket(theirs).unwrap();
        let queue = conn.new_event_queue();
        let _registry = conn.display().get_registry(&queue.handle(), ());
        let mut rig = Rig {
            event_loop,
            state,
            conn: Some((conn, queue)),
            client: Client::default(),
        };
        rig.pump(6);
        rig
    }

    fn qh(&self) -> QueueHandle<Client> {
        self.conn.as_ref().unwrap().1.handle()
    }

    /// `turns` turns of the compositor's loop and of the client's while it is connected, each drawing the output.
    fn pump(&mut self, turns: usize) {
        for _ in 0..turns {
            if let Some((conn, _)) = &self.conn {
                let _ = conn.flush();
            }
            let _ = self
                .event_loop
                .dispatch(Some(Duration::from_millis(2)), &mut self.state);
            self.state.tick();
            cupertino_server::backend::headless::render(&mut self.state);
            let _ = self.state.display_handle.flush_clients();
            if let Some((conn, queue)) = &mut self.conn {
                if let Some(guard) = conn.prepare_read() {
                    let _ = guard.read();
                }
                let _ = queue.dispatch_pending(&mut self.client);
            }
        }
    }

    /// Let what was sent take effect and what it started end.
    fn settle(&mut self) {
        self.pump(6);
        self.state.fixed_time = Some(self.state.fixed_time.unwrap() + SETTLE);
        self.pump(6);
    }

    /// `surface` shows a new buffer of `tag`'s.
    fn fill(
        &mut self,
        objects: &mut Vec<Box<dyn Fn()>>,
        surface: &wl_surface::WlSurface,
        tag: &str,
    ) {
        let buffer = shm_buffer(self.client.shm.as_ref().unwrap(), &self.qh(), tag);
        keep(objects, &buffer, wl_buffer::WlBuffer::destroy);
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, SIZE.0, SIZE.1);
        surface.commit();
    }

    fn configured(&mut self, what: &str) {
        for _ in 0..20 {
            self.pump(1);
            if self.client.configured {
                return;
            }
        }
        panic!("{what} is configured");
    }

    /// A mapped window with [`LAYERS`] layers and `extras`, all drawn, their pools named `tag`.
    fn scene(&mut self, tag: &str, extras: Extras) -> Scene {
        let qh = self.qh();
        let mut objects: Vec<Box<dyn Fn()>> = Vec::new();
        let compositor = self.client.compositor.clone().unwrap();
        let wm_base = self.client.wm_base.clone().unwrap();
        let surface = compositor.create_surface(&qh, ());
        keep(&mut objects, &surface, wl_surface::WlSurface::destroy);
        let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
        keep(&mut objects, &xdg, xdg_surface::XdgSurface::destroy);
        let toplevel = xdg.get_toplevel(&qh, ());
        keep(&mut objects, &toplevel, xdg_toplevel::XdgToplevel::destroy);
        toplevel.set_app_id("org.cupertino.test.layers".into());
        surface.commit();
        self.client.configured = false;
        self.configured("the window");
        self.fill(&mut objects, &surface, tag);
        self.settle();
        for _ in 0..LAYERS {
            let content = compositor.create_surface(&qh, ());
            keep(&mut objects, &content, wl_surface::WlSurface::destroy);
            let layer = self
                .client
                .layers
                .as_ref()
                .unwrap()
                .get_layer(&content, &surface, &qh, ());
            keep(&mut objects, &layer, CupertinoLayerV1::destroy);
            self.fill(&mut objects, &content, tag);
        }
        surface.commit();
        self.settle();
        if extras.popup {
            let popup_surface = compositor.create_surface(&qh, ());
            keep(&mut objects, &popup_surface, wl_surface::WlSurface::destroy);
            let positioner = wm_base.create_positioner(&qh, ());
            positioner.set_size(SIZE.0, SIZE.1);
            positioner.set_anchor_rect(10, 10, 1, 1);
            let popup_xdg = wm_base.get_xdg_surface(&popup_surface, &qh, ());
            keep(&mut objects, &popup_xdg, xdg_surface::XdgSurface::destroy);
            let popup = popup_xdg.get_popup(Some(&xdg), &positioner, &qh, ());
            keep(&mut objects, &popup, xdg_popup::XdgPopup::destroy);
            positioner.destroy();
            let presentation =
                self.client
                    .layers
                    .as_ref()
                    .unwrap()
                    .get_presentation(&popup_surface, &qh, ());
            keep(&mut objects, &presentation, CupertinoLayerV1::destroy);
            presentation.set_value(cupertino_layer_v1::Property::Opacity, 0.5);
            popup_surface.commit();
            self.client.configured = false;
            self.configured("the popup");
            self.fill(&mut objects, &popup_surface, tag);
            self.settle();
        }
        if extras.subsurface {
            let child = compositor.create_surface(&qh, ());
            keep(&mut objects, &child, wl_surface::WlSurface::destroy);
            let sub = self.client.subcompositor.as_ref().unwrap().get_subsurface(
                &child,
                &surface,
                &qh,
                (),
            );
            keep(&mut objects, &sub, wl_subsurface::WlSubsurface::destroy);
            sub.set_sync();
            surface.commit();
            self.fill(&mut objects, &child, tag);
            surface.commit();
            self.settle();
            // a second buffer waits for the window's next commit, which never comes
            self.fill(&mut objects, &child, tag);
            self.settle();
        }
        if extras.pointer {
            let id = self.state.windows.iter().find(|e| e.mapped).unwrap().id;
            let frame = self.state.wm.window(id).unwrap().geometry();
            let centre = Point::from((frame.x + 20.0, frame.y + 20.0));
            self.state.pointer_moved_to(centre, 0, None);
            self.settle();
        }
        if extras.token {
            let activation = self.client.activation.clone().unwrap();
            let token = activation.get_activation_token(&qh, ());
            token.set_surface(&surface);
            token.set_app_id("org.cupertino.test.layers".into());
            token.commit();
            self.settle();
            assert!(self.client.token.is_some(), "the token is made");
        }
        Scene { objects }
    }
}

/// The server's state of the window's surface and of its layers' surfaces, held weakly: each is dropped once nothing
/// holds the surface any more.
fn surface_states(rig: &Rig) -> Vec<Weak<dyn Any + Send + Sync>> {
    let window = rig.state.windows.iter().find(|e| e.mapped).unwrap();
    let parent = window.surface().clone();
    let now = rig.state.fixed_time.unwrap();
    let layers = cupertino_server::layers_v1::present(&parent, now, false);
    assert_eq!(layers.len(), LAYERS, "every layer is drawn");
    let popups: Vec<_> = smithay::desktop::PopupManager::popups_for_surface(&parent)
        .map(|(popup, _)| popup.wl_surface().clone())
        .collect();
    std::iter::once(parent)
        .chain(layers.into_iter().map(|l| l.surface))
        .chain(popups)
        .map(|s| Arc::downgrade(s.object_data().unwrap()))
        .collect()
}

/// A scene of `extras` whose pools and surfaces the server lets go of once the client `disconnects`, or else destroys
/// the scene.
fn released(tag: &str, extras: Extras, disconnects: bool) {
    let mut rig = Rig::new();
    let start = counted(tag);
    let scene = rig.scene(tag, extras);
    let shown = counted(tag);
    assert!(shown.0 > start.0, "the drawn pools are mapped: {shown:?}");
    let states = surface_states(&rig);
    if disconnects {
        drop(scene);
        rig.conn = None;
    } else {
        scene.destroy();
    }
    rig.settle();
    assert_eq!(
        settled(tag, start),
        start,
        "maps and descriptors of the pools, {shown:?} while shown"
    );
    let kept = states.iter().filter(|s| s.strong_count() > 0).count();
    // an activation token keeps the surface it was made for, without its buffers, for as long as the token is known
    let token_holds = usize::from(extras.token);
    assert_eq!(
        kept, token_holds,
        "surfaces of the window, its layers and its popups still held"
    );
}

#[test]
fn destroyed_layers_and_their_window_leave_no_pool_mapped() {
    released("cupertino-release-destroyed", Extras::default(), false);
}

#[test]
fn a_disconnected_clients_layers_leave_no_pool_mapped() {
    released("cupertino-release-disconnected", Extras::default(), true);
}

#[test]
fn a_popups_presentation_leaves_no_pool_mapped() {
    let popup = Extras {
        popup: true,
        ..Extras::default()
    };
    released("cupertino-release-popup-destroyed", popup, false);
    released("cupertino-release-popup-disconnected", popup, true);
}

#[test]
fn a_waiting_subsurface_under_the_pointer_leaves_no_pool_mapped() {
    let waiting = Extras {
        subsurface: true,
        pointer: true,
        ..Extras::default()
    };
    released("cupertino-release-subsurface-destroyed", waiting, false);
    released("cupertino-release-subsurface-disconnected", waiting, true);
}

#[test]
fn an_activation_token_leaves_no_pool_mapped() {
    let token = Extras {
        token: true,
        subsurface: true,
        ..Extras::default()
    };
    released("cupertino-release-token-destroyed", token, false);
    released("cupertino-release-token-disconnected", token, true);
}
