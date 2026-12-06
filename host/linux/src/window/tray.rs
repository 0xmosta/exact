//! Linux desktop status items via `org.kde.StatusNotifierItem` and
//! `com.canonical.dbusmenu` over `zbus` (LLP 1133.025, 2026-12-02; LLP 1015 §7).
//!
//! Each `-exact-menu="status"` button gets its own session-bus service name
//! (`org.kde.StatusNotifierItem-<pid>-<n>`) serving `/StatusNotifierItem` and
//! `/MenuBar`, registered with `org.kde.StatusNotifierWatcher`. A single
//! background actor watches `NameOwnerChanged` for watcher restarts (Plasma,
//! Waybar, or enabling GNOME's AppIndicator extension later) and logs once if
//! no watcher exists on the session bus (stock GNOME).

use super::tray_wire::{
    fallback_icon_argb32, rgba_to_argb32_be, sni_bus_name, sni_item_id, DbusMenuSnapshot,
    MenuLayoutItem, MenuPropValue,
};
use super::Event;
use exact_painted::presenter::top::{StatusItem, StatusMenuEntry};
use exact_painted::Presenter;
use exact_runner::DataSource;
use futures_lite::{future, StreamExt};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;
use winit::event_loop::EventLoopProxy;
use zbus::fdo::DBusProxy;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{
    Array, Dict, OwnedObjectPath, OwnedValue, Signature, StructureBuilder, Value,
};
use zbus::{interface, Connection};

const SNI_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const NO_MENU_PATH: &str = "/NO_DBUSMENU";
const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const WATCHER_IFACE: &str = "org.kde.StatusNotifierWatcher";

/// Icon sides (1x and 2x) published in `StatusNotifierItem.IconPixmap`.
const ICON_SIDES: [(u32, f32); 2] = [(22, 1.0), (44, 2.0)];

type WireLayout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);
type IconPixmap = (i32, i32, Vec<u8>);
type ToolTip = (String, Vec<IconPixmap>, String, String);
type SyncEpoch = (u64, Vec<(u32, usize)>, bool);

/// UI-thread handle to the Linux StatusNotifierItem background actor.
pub(super) struct TrayHost {
    app_id: String,
    app_name: String,
    tx: Option<async_channel::Sender<Vec<ItemSpec>>>,
    thread: Option<JoinHandle<()>>,
    last_epoch: Option<SyncEpoch>,
    items: Vec<StatusItem>,
}

impl TrayHost {
    /// Start the session-bus tray actor. Does not block the window UI thread.
    pub(super) fn new(app_id: String, app_name: String, proxy: EventLoopProxy<Event>) -> Self {
        let (tx, rx) = async_channel::unbounded::<Vec<ItemSpec>>();
        let thread = std::thread::Builder::new()
            .name("exact-linux-tray".into())
            .spawn(move || {
                async_io::block_on(run_actor(rx, proxy));
            })
            .ok();
        Self {
            app_id,
            app_name,
            tx: Some(tx),
            thread,
            last_epoch: None,
            items: Vec::new(),
        }
    }

    /// Look up the latest synced status item for `node` (used by `TrayActivate`).
    pub(super) fn item(&self, node: u32) -> Option<&StatusItem> {
        self.items.iter().find(|item| item.node == node)
    }

    /// Whether any status item is currently synced from the tree.
    pub(super) fn has_items(&self) -> bool {
        !self.items.is_empty()
    }

    /// Reconcile placed `-exact-menu="status"` buttons against the presenter tree.
    pub(super) fn sync<D: DataSource>(&mut self, presenter: &mut Presenter<D>, dark_panel: bool) {
        let status = presenter.status_items();
        let images: Vec<(u32, u32)> = status
            .iter()
            .filter_map(|item| item.image.map(|img| (img, 44)))
            .collect();
        let revision = presenter.sync_status_images(&images);
        let epoch = (presenter.host().kernel().epoch(), revision, dark_panel);
        if self.last_epoch.as_ref() == Some(&epoch) {
            return;
        }
        self.last_epoch = Some(epoch);
        let total = status.len();
        let mut specs = Vec::with_capacity(total);
        for (index, item) in status.iter().enumerate() {
            let id = sni_item_id(&self.app_id, item.name.as_deref(), index, total);
            let title = if item.label.is_empty() {
                self.app_name.clone()
            } else {
                item.label.clone()
            };
            let icons = render_icons(presenter, item, dark_panel);
            let menu = if item.menu {
                presenter
                    .status_menu_tree(item.node, Some("Quit"))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            specs.push(ItemSpec {
                node: item.node,
                id,
                title,
                item_is_menu: item.menu && !item.press,
                has_menu: item.menu,
                icons,
                menu,
            });
        }
        self.items = status;
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(specs);
        }
    }
}

impl Drop for TrayHost {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn render_icons<D: DataSource>(
    presenter: &mut Presenter<D>,
    item: &StatusItem,
    dark_panel: bool,
) -> Vec<(i32, i32, Vec<u8>)> {
    let mut out = Vec::with_capacity(ICON_SIDES.len());
    for (side, scale) in ICON_SIDES {
        let drawn = item
            .image
            .and_then(|image| presenter.status_icon(image, side, scale, dark_panel));
        let argb = match drawn {
            Some(Ok(pixmap)) => rgba_to_argb32_be(pixmap.data(), item.disabled),
            Some(Err(error)) => {
                presenter
                    .host_mut()
                    .log(format!("status item: its image did not draw: {error}"));
                fallback_icon_argb32(side, dark_panel, item.disabled)
            }
            None => fallback_icon_argb32(side, dark_panel, item.disabled),
        };
        out.push((side as i32, side as i32, argb));
    }
    out
}

#[derive(Clone)]
struct ItemSpec {
    node: u32,
    id: String,
    title: String,
    item_is_menu: bool,
    has_menu: bool,
    icons: Vec<(i32, i32, Vec<u8>)>,
    menu: Vec<StatusMenuEntry>,
}

struct SharedItem {
    node: u32,
    id: String,
    title: String,
    item_is_menu: bool,
    has_menu: bool,
    icons: Vec<(i32, i32, Vec<u8>)>,
    menu: DbusMenuSnapshot,
}

impl SharedItem {
    fn from_spec(spec: ItemSpec) -> Self {
        let mut menu = DbusMenuSnapshot::default();
        if spec.has_menu {
            menu.update(&spec.menu);
        }
        Self {
            node: spec.node,
            id: spec.id,
            title: spec.title,
            item_is_menu: spec.item_is_menu,
            has_menu: spec.has_menu,
            icons: spec.icons,
            menu,
        }
    }
}

struct SniObject {
    state: Arc<RwLock<SharedItem>>,
    proxy: EventLoopProxy<Event>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl SniObject {
    #[zbus(property)]
    fn category(&self) -> String {
        "ApplicationStatus".to_owned()
    }

    #[zbus(property)]
    fn id(&self) -> String {
        self.state.read().unwrap().id.clone()
    }

    #[zbus(property)]
    fn title(&self) -> String {
        self.state.read().unwrap().title.clone()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "Active".to_owned()
    }

    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        self.state.read().unwrap().icons.clone()
    }

    #[zbus(property)]
    fn overlay_icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn overlay_icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn attention_icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_movie_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn tool_tip(&self) -> ToolTip {
        let title = self.state.read().unwrap().title.clone();
        (String::new(), Vec::new(), title, String::new())
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        self.state.read().unwrap().item_is_menu
    }

    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        let path = if self.state.read().unwrap().has_menu {
            MENU_PATH
        } else {
            NO_MENU_PATH
        };
        OwnedObjectPath::try_from(path).unwrap()
    }

    fn provide_xdg_activation_token(&self, token: String) {
        let _ = self.proxy.send_event(Event::TrayActivationToken(token));
    }

    fn activate(&self, _x: i32, _y: i32) {
        let node = self.state.read().unwrap().node;
        let _ = self.proxy.send_event(Event::TrayActivate { node });
    }

    fn secondary_activate(&self, _x: i32, _y: i32) {}

    fn context_menu(&self, _x: i32, _y: i32) {}

    fn scroll(&self, _delta: i32, _orientation: String) {}

    #[zbus(signal)]
    async fn new_title(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

struct MenuObject {
    state: Arc<RwLock<SharedItem>>,
    proxy: EventLoopProxy<Event>,
}

#[interface(name = "com.canonical.dbusmenu")]
impl MenuObject {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn text_direction(&self) -> String {
        "ltr".to_owned()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "normal".to_owned()
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        property_names: Vec<String>,
    ) -> zbus::fdo::Result<(u32, WireLayout)> {
        let refs: Vec<&str> = property_names.iter().map(String::as_str).collect();
        let state = self.state.read().unwrap();
        let (revision, item) = state
            .menu
            .layout(parent_id, recursion_depth, &refs)
            .ok_or_else(|| zbus::fdo::Error::Failed(format!("unknown menu item {parent_id}")))?;
        Ok((revision, layout_to_wire(&item)))
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        property_names: Vec<String>,
    ) -> zbus::fdo::Result<Vec<(i32, HashMap<String, OwnedValue>)>> {
        let refs: Vec<&str> = property_names.iter().map(String::as_str).collect();
        let state = self.state.read().unwrap();
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(props) = state.menu.properties_of(id, &refs) {
                out.push((id, props_to_map(&props)));
            }
        }
        Ok(out)
    }

    fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
        let state = self.state.read().unwrap();
        let props = state
            .menu
            .properties_of(id, &[name.as_str()])
            .ok_or_else(|| zbus::fdo::Error::Failed(format!("unknown menu item {id}")))?;
        props
            .into_iter()
            .next()
            .map(|(_, value)| prop_to_owned_value(&value))
            .ok_or_else(|| zbus::fdo::Error::Failed(format!("unknown property {name}")))
    }

    fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
        if event_id == "clicked" {
            self.dispatch_click(id);
        }
    }

    fn event_group(
        &self,
        events: Vec<(i32, String, OwnedValue, u32)>,
    ) -> zbus::fdo::Result<Vec<i32>> {
        for (id, event_id, _, _) in events {
            if event_id == "clicked" {
                self.dispatch_click(id);
            }
        }
        Ok(Vec::new())
    }

    fn about_to_show(&self, _id: i32) -> zbus::fdo::Result<bool> {
        Ok(false)
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> zbus::fdo::Result<(Vec<i32>, Vec<i32>)> {
        Ok((Vec::new(), Vec::new()))
    }

    #[zbus(signal)]
    async fn layout_updated(
        emitter: &SignalEmitter<'_>,
        revision: u32,
        parent: i32,
    ) -> zbus::Result<()>;
}

impl MenuObject {
    fn dispatch_click(&self, id: i32) {
        let state = self.state.read().unwrap();
        if let Some(action) = state.menu.action_for(id) {
            let _ = self.proxy.send_event(Event::TrayMenuInvoke {
                node: state.node,
                action,
            });
        }
    }
}

fn prop_to_owned_value(value: &MenuPropValue) -> OwnedValue {
    match value {
        MenuPropValue::Str(s) => Value::from(s.as_str()).try_into().unwrap(),
        MenuPropValue::Bool(b) => Value::from(*b).try_into().unwrap(),
        MenuPropValue::Int(n) => Value::from(*n).try_into().unwrap(),
    }
}

fn props_to_map(props: &[(&'static str, MenuPropValue)]) -> HashMap<String, OwnedValue> {
    let mut map = HashMap::with_capacity(props.len());
    for (key, value) in props {
        map.insert((*key).to_owned(), prop_to_owned_value(value));
    }
    map
}

fn layout_to_wire(item: &MenuLayoutItem) -> WireLayout {
    let props = props_to_map(&item.props);
    let children = item
        .children
        .iter()
        .map(|child| OwnedValue::try_from(Value::Structure(layout_to_structure(child))).unwrap())
        .collect();
    (item.id, props, children)
}

fn layout_to_structure(item: &MenuLayoutItem) -> zbus::zvariant::Structure<'static> {
    let mut dict = Dict::new(&Signature::Str, &Signature::Variant);
    for (key, value) in &item.props {
        let val = Value::Value(Box::new(prop_to_owned_value(value).into()));
        dict.append(Value::from(*key), val)
            .expect("dbusmenu property dict entry");
    }
    let mut children = Array::new(&Signature::Variant);
    for child in &item.children {
        let sub = Value::Value(Box::new(Value::Structure(layout_to_structure(child))));
        children.append(sub).expect("dbusmenu child variant");
    }
    StructureBuilder::new()
        .append_field(Value::I32(item.id))
        .append_field(Value::Dict(dict))
        .append_field(Value::Array(children))
        .build()
        .unwrap()
}

struct LiveItem {
    id: String,
    service_name: String,
    conn: Connection,
    state: Arc<RwLock<SharedItem>>,
}

enum ActorEvent {
    Sync(Option<Vec<ItemSpec>>),
    WatcherChanged(bool),
}

async fn run_actor(rx: async_channel::Receiver<Vec<ItemSpec>>, proxy: EventLoopProxy<Event>) {
    let watcher_conn = match Connection::session().await {
        Ok(conn) => conn,
        Err(_) => return,
    };
    let mut watcher_stream = match DBusProxy::new(&watcher_conn).await {
        Ok(dbus) => dbus
            .receive_name_owner_changed_with_args(&[(0, WATCHER_NAME)])
            .await
            .ok(),
        Err(_) => None,
    };

    let pid = std::process::id();
    let mut next_serial = 1u32;
    let mut live: Vec<LiveItem> = Vec::new();
    let mut logged_no_watcher = false;

    loop {
        let event = if let Some(stream) = watcher_stream.as_mut() {
            let next_cmd = async { ActorEvent::Sync(rx.recv().await.ok()) };
            let next_watcher = async {
                match stream.next().await {
                    Some(signal) => {
                        let appeared = signal
                            .args()
                            .ok()
                            .and_then(|args| args.new_owner.as_ref().map(|o| !o.is_empty()))
                            .unwrap_or(false);
                        ActorEvent::WatcherChanged(appeared)
                    }
                    None => ActorEvent::WatcherChanged(false),
                }
            };
            future::or(next_cmd, next_watcher).await
        } else {
            ActorEvent::Sync(rx.recv().await.ok())
        };

        match event {
            ActorEvent::Sync(None) => break,
            ActorEvent::WatcherChanged(true) => {
                for item in &live {
                    let _ = register_with_watcher(&item.conn, &item.service_name).await;
                }
            }
            ActorEvent::WatcherChanged(false) => {}
            ActorEvent::Sync(Some(mut specs)) => {
                // Drain queued intermediate syncs so rapid commits coalesce.
                while let Ok(newer) = rx.try_recv() {
                    specs = newer;
                }
                reconcile(
                    &mut live,
                    specs,
                    pid,
                    &mut next_serial,
                    &mut logged_no_watcher,
                    &proxy,
                )
                .await;
            }
        }
    }
}

async fn reconcile(
    live: &mut Vec<LiveItem>,
    specs: Vec<ItemSpec>,
    pid: u32,
    next_serial: &mut u32,
    logged_no_watcher: &mut bool,
    proxy: &EventLoopProxy<Event>,
) {
    let wanted_ids: Vec<&str> = specs.iter().map(|s| s.id.as_str()).collect();
    // Dropping a removed LiveItem closes its D-Bus connection, removing the tray icon.
    live.retain(|item| wanted_ids.contains(&item.id.as_str()));

    for spec in specs {
        if let Some(existing) = live.iter_mut().find(|item| item.id == spec.id) {
            update_live_item(existing, spec).await;
            continue;
        }
        let service_name = sni_bus_name(pid, *next_serial);
        *next_serial = next_serial.wrapping_add(1).max(1);
        match spawn_live_item(spec, service_name, proxy.clone()).await {
            Ok((item, registered)) => {
                if !registered && !*logged_no_watcher {
                    *logged_no_watcher = true;
                    let _ = proxy.send_event(Event::TrayJournal(
                        "status item: no StatusNotifierWatcher on the session bus; tray icons stay hidden until a panel registers one".to_owned(),
                    ));
                }
                live.push(item);
            }
            Err(error) => {
                let _ = proxy.send_event(Event::TrayJournal(format!(
                    "status item: failed to export StatusNotifierItem: {error}"
                )));
            }
        }
    }
}

async fn spawn_live_item(
    spec: ItemSpec,
    service_name: String,
    proxy: EventLoopProxy<Event>,
) -> zbus::Result<(LiveItem, bool)> {
    let id = spec.id.clone();
    let state = Arc::new(RwLock::new(SharedItem::from_spec(spec)));
    let conn = Connection::session().await?;
    conn.object_server()
        .at(
            SNI_PATH,
            SniObject {
                state: state.clone(),
                proxy: proxy.clone(),
            },
        )
        .await?;
    conn.object_server()
        .at(
            MENU_PATH,
            MenuObject {
                state: state.clone(),
                proxy,
            },
        )
        .await?;
    conn.request_name(service_name.as_str()).await?;
    let registered = register_with_watcher(&conn, &service_name).await;
    Ok((
        LiveItem {
            id,
            service_name,
            conn,
            state,
        },
        registered,
    ))
}

async fn update_live_item(item: &mut LiveItem, spec: ItemSpec) {
    let (title_changed, icon_changed, menu_revision) = {
        let mut state = item.state.write().unwrap();
        state.node = spec.node;
        state.item_is_menu = spec.item_is_menu;
        state.has_menu = spec.has_menu;
        let title_changed = state.title != spec.title;
        if title_changed {
            state.title = spec.title;
        }
        let icon_changed = state.icons != spec.icons;
        if icon_changed {
            state.icons = spec.icons;
        }
        let menu_changed = if spec.has_menu {
            state.menu.update(&spec.menu)
        } else {
            state.menu.update(&[])
        };
        let rev = menu_changed.then_some(state.menu.revision());
        (title_changed, icon_changed, rev)
    };
    if title_changed || icon_changed {
        if let Ok(iface) = item
            .conn
            .object_server()
            .interface::<_, SniObject>(SNI_PATH)
            .await
        {
            let emitter = iface.signal_emitter();
            if title_changed {
                let _ = SniObject::new_title(emitter).await;
                let _ = SniObject::new_tool_tip(emitter).await;
            }
            if icon_changed {
                let _ = SniObject::new_icon(emitter).await;
            }
        }
    }
    if let Some(revision) = menu_revision {
        if let Ok(iface) = item
            .conn
            .object_server()
            .interface::<_, MenuObject>(MENU_PATH)
            .await
        {
            let _ = MenuObject::layout_updated(iface.signal_emitter(), revision, 0).await;
        }
    }
}

async fn register_with_watcher(conn: &Connection, service_name: &str) -> bool {
    conn.call_method(
        Some(WATCHER_NAME),
        WATCHER_PATH,
        Some(WATCHER_IFACE),
        "RegisterStatusNotifierItem",
        &(service_name,),
    )
    .await
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use exact_painted::presenter::top::StatusMenuAction;

    #[test]
    fn layout_to_structure_emits_exact_dbusmenu_signature() {
        let mut snap = DbusMenuSnapshot::default();
        snap.update(&[
            StatusMenuEntry::Header("Sessions".into()),
            StatusMenuEntry::Item {
                action: StatusMenuAction::Node(1, 1),
                label: "Open_Main".into(),
                enabled: true,
                checkable: true,
                checked: true,
                children: Vec::new(),
            },
            StatusMenuEntry::Item {
                action: StatusMenuAction::Node(2, 1),
                label: "More".into(),
                enabled: true,
                checkable: false,
                checked: false,
                children: vec![StatusMenuEntry::Item {
                    action: StatusMenuAction::Node(3, 1),
                    label: "Child".into(),
                    enabled: true,
                    checkable: false,
                    checked: false,
                    children: Vec::new(),
                }],
            },
            StatusMenuEntry::Separator,
            StatusMenuEntry::Item {
                action: StatusMenuAction::Quit,
                label: "Quit".into(),
                enabled: true,
                checkable: false,
                checked: false,
                children: Vec::new(),
            },
        ]);
        let (_, layout) = snap.layout(0, -1, &[]).expect("root layout");
        let structure = layout_to_structure(&layout);
        assert_eq!(structure.signature().to_string(), "(ia{sv}av)");
        let wire = layout_to_wire(&layout);
        assert_eq!(wire.0, 0);
        assert_eq!(wire.2.len(), 5);
    }
}
