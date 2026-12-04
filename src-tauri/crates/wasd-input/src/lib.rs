use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use wasd_scrcpy::{encode_inject_touch_event, ScrcpyControlHandle, TouchAction};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum KeyNodeType {
    Wasd,
    Aim,
    Fire,
    RapidFire,
    Scope,
    FreeLook,
    MobaSkill,
    Tap,
    Swipe,
    PinchZoom,
    Macro,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroStep {
    pub x: f64,
    pub y: f64,
    pub delay_ms: u64,
    pub hold_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyNode {
    pub id: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: KeyNodeType,
    pub trigger_key: String,
    pub secondary_key: Option<String>,
    pub x: f64,
    pub y: f64,
    pub end_x: Option<f64>,
    pub end_y: Option<f64>,
    pub radius: f64,
    pub scene: String,
    #[serde(default)]
    pub rapid_fire_hz: u32,
    #[serde(default)]
    pub macro_steps: Vec<MacroStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeymapProfile {
    pub id: String,
    pub name: String,
    pub active_scene: String,
    pub scene_hotkeys: HashMap<String, String>,
    pub nodes: Vec<KeyNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MouseSettings {
    pub sensitivity_x: f64,
    pub sensitivity_y: f64,
    pub ads_multiplier: f64,
    pub recoil_assist: f64,
    pub aim_toggle_key: String,
    pub free_look_key: String,
    pub invert_y: bool,
}

impl Default for MouseSettings {
    fn default() -> Self {
        Self {
            sensitivity_x: 1.0,
            sensitivity_y: 1.0,
            ads_multiplier: 0.65,
            recoil_assist: 0.0,
            aim_toggle_key: "ControlLeft".into(),
            free_look_key: "AltLeft".into(),
            invert_y: false,
        }
    }
}

#[derive(Debug, Default)]
pub struct PointerAllocator {
    active: HashMap<String, i64>,
}

impl PointerAllocator {
    const POOL: [i64; 10] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];

    pub fn acquire(&mut self, tag: &str) -> Option<i64> {
        if let Some(&id) = self.active.get(tag) {
            return Some(id);
        }
        for id in Self::POOL {
            if !self.active.values().any(|&v| v == id) {
                self.active.insert(tag.to_string(), id);
                return Some(id);
            }
        }
        None
    }

    pub fn get(&self, tag: &str) -> Option<i64> {
        self.active.get(tag).copied()
    }

    pub fn release(&mut self, tag: &str) -> Option<i64> {
        self.active.remove(tag)
    }

    pub fn release_all(&mut self) -> Vec<(String, i64)> {
        self.active.drain().collect()
    }
}

struct EngineState {
    profile: KeymapProfile,
    mouse: MouseSettings,
    allocator: PointerAllocator,
    pressed_keys: HashSet<String>,
    active_positions: HashMap<String, (i32, i32)>,
    phone_w: u16,
    phone_h: u16,
    aim_locked: bool,
    scope_held: bool,
    fire_held: bool,
    free_look_held: bool,
    wasd_down: bool,
    aim_down: bool,
    free_down: bool,
    aim_accum_x: f64,
    aim_accum_y: f64,
    free_accum_x: f64,
    free_accum_y: f64,
    cursor_norm_x: f64,
    cursor_norm_y: f64,
    rapid_fire_active: bool,
}

#[derive(Clone)]
pub struct KeymapEngine {
    state: Arc<Mutex<EngineState>>,
    sender: Arc<dyn Fn(Vec<u8>) + Send + Sync>,
    on_aim_changed: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    on_scene_changed: Option<Arc<dyn Fn(String) + Send + Sync>>,
}

impl KeymapEngine {
    pub fn from_control(
        profile: KeymapProfile,
        mouse: MouseSettings,
        control: ScrcpyControlHandle,
    ) -> Self {
        let (w, h) = control.dimensions();
        Self::new(profile, mouse, w, h, Arc::new(move |pkt| control.send(pkt)))
    }

    pub fn new(
        profile: KeymapProfile,
        mouse: MouseSettings,
        phone_w: u16,
        phone_h: u16,
        sender: Arc<dyn Fn(Vec<u8>) + Send + Sync>,
    ) -> Self {
        Self {
            state: Arc::new(Mutex::new(EngineState {
                profile,
                mouse,
                allocator: PointerAllocator::default(),
                pressed_keys: HashSet::new(),
                active_positions: HashMap::new(),
                phone_w: phone_w.max(1),
                phone_h: phone_h.max(1),
                aim_locked: false,
                scope_held: false,
                fire_held: false,
                free_look_held: false,
                wasd_down: false,
                aim_down: false,
                free_down: false,
                aim_accum_x: 0.0,
                aim_accum_y: 0.0,
                free_accum_x: 0.0,
                free_accum_y: 0.0,
                cursor_norm_x: 0.5,
                cursor_norm_y: 0.5,
                rapid_fire_active: false,
            })),
            sender,
            on_aim_changed: None,
            on_scene_changed: None,
        }
    }

    pub fn set_callbacks(
        &mut self,
        on_aim: Arc<dyn Fn(bool) + Send + Sync>,
        on_scene: Arc<dyn Fn(String) + Send + Sync>,
    ) {
        self.on_aim_changed = Some(on_aim);
        self.on_scene_changed = Some(on_scene);
    }

    pub fn set_phone_dimensions(&self, w: u16, h: u16) {
        if w == 0 || h == 0 {
            return;
        }
        let mut s = self.state.lock();
        s.phone_w = w;
        s.phone_h = h;
    }

    pub fn update_profile(&self, profile: KeymapProfile) {
        let pkts = {
            let mut s = self.state.lock();
            let p = Self::release_all_locked(&mut s);
            s.profile = profile;
            p
        };
        for p in pkts {
            (self.sender)(p);
        }
    }

    pub fn update_mouse(&self, mouse: MouseSettings) {
        self.state.lock().mouse = mouse;
    }

    pub fn is_aim_locked(&self) -> bool {
        self.state.lock().aim_locked
    }

    pub fn set_aim_locked(&self, locked: bool) {
        let mut emit_pkts = Vec::new();
        let changed = {
            let mut s = self.state.lock();
            if s.aim_locked == locked {
                false
            } else {
                s.aim_locked = locked;
                if !locked {
                    if let Some(p) = Self::end_aim_locked(&mut s) {
                        emit_pkts.extend(p);
                    }
                    if let Some(p) = Self::end_free_locked(&mut s) {
                        emit_pkts.extend(p);
                    }
                    s.scope_held = false;
                    s.fire_held = false;
                    s.rapid_fire_active = false;
                }
                true
            }
        };
        for p in emit_pkts {
            (self.sender)(p);
        }
        if changed {
            if let Some(cb) = &self.on_aim_changed {
                cb(locked);
            }
        }
    }

    pub fn handle_key_down(&self, code: &str) -> bool {
        if code.is_empty() {
            return false;
        }
        let mut pkts = Vec::new();
        let mut aim_changed: Option<bool> = None;
        let mut scene_changed: Option<String> = None;
        let mut async_swipe: Option<KeyNode> = None;
        let mut async_macro: Option<KeyNode> = None;
        let mut async_rapid: Option<KeyNode> = None;
        let mut handled = false;

        {
            let mut s = self.state.lock();
            if !s.pressed_keys.insert(code.to_string()) {
                return true;
            }

            if eq_key(code, &s.mouse.aim_toggle_key) {
                s.aim_locked = !s.aim_locked;
                let locked = s.aim_locked;
                if !locked {
                    pkts.extend(Self::end_aim_locked(&mut s).unwrap_or_default());
                    pkts.extend(Self::end_free_locked(&mut s).unwrap_or_default());
                    s.scope_held = false;
                    s.fire_held = false;
                    s.rapid_fire_active = false;
                }
                aim_changed = Some(locked);
                handled = true;
            } else if let Some(new_scene) = s.profile.scene_hotkeys.get(code).cloned() {
                if !s.profile.active_scene.eq_ignore_ascii_case(&new_scene) {
                    pkts.extend(Self::release_all_locked(&mut s));
                    s.profile.active_scene = new_scene.clone();
                    scene_changed = Some(new_scene);
                }
                handled = true;
            } else if eq_key(code, &s.mouse.free_look_key) && s.aim_locked {
                s.free_look_held = true;
                pkts.extend(Self::start_free_locked(&mut s, None));
                handled = true;
            } else if is_wasd_or_sprint(code) {
                pkts.extend(Self::update_wasd_locked(&mut s));
                handled = true;
            } else if let Some(node) = find_active_by_trigger(&s.profile, code).cloned() {
                match node.kind {
                    KeyNodeType::Tap | KeyNodeType::Fire | KeyNodeType::Scope => {
                        if node.kind == KeyNodeType::Scope {
                            s.scope_held = true;
                        }
                        if node.kind == KeyNodeType::Fire {
                            s.fire_held = true;
                        }
                        let tag = format!("node:{}", node.id);
                        pkts.extend(Self::touch_down_norm(&mut s, &tag, node.x, node.y));
                        handled = true;
                    }
                    KeyNodeType::RapidFire => {
                        s.rapid_fire_active = true;
                        async_rapid = Some(node);
                        handled = true;
                    }
                    KeyNodeType::FreeLook => {
                        s.free_look_held = true;
                        pkts.extend(Self::start_free_locked(&mut s, Some(&node)));
                        handled = true;
                    }
                    KeyNodeType::MobaSkill => {
                        let cx = s.cursor_norm_x;
                        let cy = s.cursor_norm_y;
                        let dx = (cx - 0.5) * node.radius * 2.2;
                        let dy = (cy - 0.5) * node.radius * 2.2;
                        let tag = format!("moba:{}", node.id);
                        pkts.extend(Self::touch_down_norm(&mut s, &tag, node.x, node.y));
                        pkts.extend(Self::touch_move_norm(&mut s, &tag, node.x + dx, node.y + dy));
                        handled = true;
                    }
                    KeyNodeType::Swipe => {
                        async_swipe = Some(node);
                        handled = true;
                    }
                    KeyNodeType::Macro => {
                        async_macro = Some(node);
                        handled = true;
                    }
                    KeyNodeType::Wasd | KeyNodeType::Aim | KeyNodeType::PinchZoom => {}
                }
            }
        }

        for p in pkts {
            (self.sender)(p);
        }
        if let Some(locked) = aim_changed {
            if let Some(cb) = &self.on_aim_changed {
                cb(locked);
            }
        }
        if let Some(sc) = scene_changed {
            if let Some(cb) = &self.on_scene_changed {
                cb(sc);
            }
        }
        if let Some(n) = async_swipe {
            self.spawn_swipe(n);
        }
        if let Some(n) = async_macro {
            self.spawn_macro(n);
        }
        if let Some(n) = async_rapid {
            self.spawn_rapid_fire(n);
        }

        handled
    }

    pub fn handle_key_up(&self, code: &str) -> bool {
        if code.is_empty() {
            return false;
        }
        let mut pkts = Vec::new();
        let mut handled = false;
        {
            let mut s = self.state.lock();
            s.pressed_keys.remove(code);

            if eq_key(code, &s.mouse.free_look_key) {
                s.free_look_held = false;
                pkts.extend(Self::end_free_locked(&mut s).unwrap_or_default());
                handled = true;
            } else if is_wasd_or_sprint(code) {
                pkts.extend(Self::update_wasd_locked(&mut s));
                handled = true;
            } else if let Some(node) = find_active_by_trigger(&s.profile, code).cloned() {
                match node.kind {
                    KeyNodeType::Tap | KeyNodeType::Fire | KeyNodeType::Scope => {
                        if node.kind == KeyNodeType::Scope {
                            s.scope_held = false;
                        }
                        if node.kind == KeyNodeType::Fire {
                            s.fire_held = false;
                        }
                        let tag = format!("node:{}", node.id);
                        pkts.extend(Self::touch_up(&mut s, &tag));
                        handled = true;
                    }
                    KeyNodeType::RapidFire => {
                        s.rapid_fire_active = false;
                        handled = true;
                    }
                    KeyNodeType::MobaSkill => {
                        let tag = format!("moba:{}", node.id);
                        pkts.extend(Self::touch_up(&mut s, &tag));
                        handled = true;
                    }
                    KeyNodeType::FreeLook => {
                        s.free_look_held = false;
                        pkts.extend(Self::end_free_locked(&mut s).unwrap_or_default());
                        handled = true;
                    }
                    _ => {}
                }
            }
        }
        for p in pkts {
            (self.sender)(p);
        }
        handled
    }

    pub fn handle_raw_mouse_delta(&self, dx: i32, dy: i32) {
        if dx == 0 && dy == 0 {
            return;
        }
        let mut pkts = Vec::new();
        {
            let mut s = self.state.lock();
            if !s.aim_locked {
                return;
            }

            let base_scale = (s.phone_w.min(s.phone_h) as f64) / 950.0;
            let ads = if s.scope_held { s.mouse.ads_multiplier } else { 1.0 };
            let recoil = if s.fire_held { s.mouse.recoil_assist * 0.45 } else { 0.0 };
            let sx = (dx as f64) * s.mouse.sensitivity_x * base_scale * ads;
            let sy = (dy as f64) * s.mouse.sensitivity_y * base_scale * ads * (if s.mouse.invert_y { -1.0 } else { 1.0 }) + recoil;

            if s.free_look_held {
                if let Some(free) = find_active_by_type(&s.profile, KeyNodeType::FreeLook).cloned() {
                    if !s.free_down {
                        pkts.extend(Self::start_free_locked(&mut s, Some(&free)));
                    }
                    s.free_accum_x += sx;
                    s.free_accum_y += sy;
                    let max_off = (s.phone_w.min(s.phone_h) as f64) * 0.25;
                    let cx = norm_x(s.phone_w, free.x) as f64;
                    let cy = norm_y(s.phone_h, free.y) as f64;
                    let tx = (cx + s.free_accum_x).clamp((cx - max_off).max(4.0), (cx + max_off).min((s.phone_w - 4) as f64));
                    let ty = (cy + s.free_accum_y).clamp((cy - max_off).max(4.0), (cy + max_off).min((s.phone_h - 4) as f64));
                    pkts.extend(Self::touch_move_px(&mut s, "freelook", tx.round() as i32, ty.round() as i32));
                }
            } else if let Some(aim) = find_active_by_type(&s.profile, KeyNodeType::Aim).cloned() {
                if !s.aim_down {
                    let cx = norm_x(s.phone_w, aim.x);
                    let cy = norm_y(s.phone_h, aim.y);
                    s.aim_accum_x = cx as f64;
                    s.aim_accum_y = cy as f64;
                    pkts.extend(Self::touch_down_px(&mut s, "aim", cx, cy));
                    s.aim_down = true;
                }
                let nx = s.aim_accum_x + sx;
                let ny = s.aim_accum_y + sy;
                let min_x = (s.phone_w as f64) * 0.28;
                let max_x = (s.phone_w as f64) * 0.96;
                let min_y = (s.phone_h as f64) * 0.08;
                let max_y = (s.phone_h as f64) * 0.92;

                if nx < min_x || nx > max_x || ny < min_y || ny > max_y {
                    pkts.extend(Self::touch_up(&mut s, "aim"));
                    let cx = norm_x(s.phone_w, aim.x);
                    let cy = norm_y(s.phone_h, aim.y);
                    s.aim_accum_x = (cx as f64) + sx;
                    s.aim_accum_y = (cy as f64) + sy;
                    let ax = s.aim_accum_x.round() as i32;
                    let ay = s.aim_accum_y.round() as i32;
                    pkts.extend(Self::touch_down_px(&mut s, "aim", cx, cy));
                    pkts.extend(Self::touch_move_px(&mut s, "aim", ax, ay));
                } else {
                    s.aim_accum_x = nx;
                    s.aim_accum_y = ny;
                    pkts.extend(Self::touch_move_px(&mut s, "aim", nx.round() as i32, ny.round() as i32));
                }
            }
        }
        for p in pkts {
            (self.sender)(p);
        }
    }

    pub fn handle_mouse_button(&self, button: &str, down: bool) {
        let toggle = {
            let s = self.state.lock();
            eq_key(button, &s.mouse.aim_toggle_key)
        };
        if toggle {
            if down {
                let target = !self.is_aim_locked();
                self.set_aim_locked(target);
            }
            return;
        }
        if !self.is_aim_locked() {
            return;
        }
        if down {
            self.handle_key_down(button);
        } else {
            self.handle_key_up(button);
        }
    }

    pub fn update_cursor_norm(&self, nx: f64, ny: f64) {
        let mut s = self.state.lock();
        s.cursor_norm_x = nx.clamp(0.0, 1.0);
        s.cursor_norm_y = ny.clamp(0.0, 1.0);
    }

    pub fn release_all(&self) {
        let pkts = {
            let mut s = self.state.lock();
            Self::release_all_locked(&mut s)
        };
        for p in pkts {
            (self.sender)(p);
        }
    }

    fn spawn_swipe(&self, node: KeyNode) {
        let state = self.state.clone();
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let tag = format!("swipe:{}", node.id);
            let (sx, sy, ex, ey) = {
                let mut s = state.lock();
                let sx = norm_x(s.phone_w, node.x);
                let sy = norm_y(s.phone_h, node.y);
                let ex = norm_x(s.phone_w, node.end_x.unwrap_or(node.x));
                let ey = norm_y(s.phone_h, node.end_y.unwrap_or((node.y - 0.2).clamp(0.05, 0.95)));
                for p in Self::touch_down_px(&mut s, &tag, sx, sy) {
                    (sender)(p);
                }
                (sx, sy, ex, ey)
            };
            for step in 1..=8 {
                std::thread::sleep(std::time::Duration::from_millis(14));
                let t = (step as f64) / 8.0;
                let px = (sx as f64 + ((ex - sx) as f64) * t).round() as i32;
                let py = (sy as f64 + ((ey - sy) as f64) * t).round() as i32;
                let pkts = {
                    let mut s = state.lock();
                    Self::touch_move_px(&mut s, &tag, px, py)
                };
                for p in pkts {
                    (sender)(p);
                }
            }
            let up = {
                let mut s = state.lock();
                Self::touch_up(&mut s, &tag)
            };
            for p in up {
                (sender)(p);
            }
        });
    }

    fn spawn_macro(&self, node: KeyNode) {
        let state = self.state.clone();
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            for (idx, step) in node.macro_steps.iter().enumerate() {
                if step.delay_ms > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(step.delay_ms));
                }
                let tag = format!("macro:{}:{idx}", node.id);
                let down = {
                    let mut s = state.lock();
                    Self::touch_down_norm(&mut s, &tag, step.x, step.y)
                };
                for p in down {
                    (sender)(p);
                }
                std::thread::sleep(std::time::Duration::from_millis(step.hold_ms.max(20)));
                let up = {
                    let mut s = state.lock();
                    Self::touch_up(&mut s, &tag)
                };
                for p in up {
                    (sender)(p);
                }
            }
        });
    }

    fn spawn_rapid_fire(&self, node: KeyNode) {
        let state = self.state.clone();
        let sender = self.sender.clone();
        let interval_ms = (1000 / node.rapid_fire_hz.clamp(2, 30)).max(25) as u64;
        std::thread::spawn(move || {
            let tag = format!("rapid:{}", node.id);
            loop {
                let (active, down) = {
                    let mut s = state.lock();
                    if !s.rapid_fire_active {
                        break;
                    }
                    (true, Self::touch_down_norm(&mut s, &tag, node.x, node.y))
                };
                if !active {
                    break;
                }
                for p in down {
                    (sender)(p);
                }
                std::thread::sleep(std::time::Duration::from_millis(interval_ms / 2));
                let up = {
                    let mut s = state.lock();
                    Self::touch_up(&mut s, &tag)
                };
                for p in up {
                    (sender)(p);
                }
                std::thread::sleep(std::time::Duration::from_millis(interval_ms / 2));
            }
        });
    }

    fn update_wasd_locked(s: &mut EngineState) -> Vec<Vec<u8>> {
        let Some(wasd) = find_active_by_type(&s.profile, KeyNodeType::Wasd).cloned() else {
            return Vec::new();
        };
        let mut vx = 0.0f64;
        let mut vy = 0.0f64;
        if s.pressed_keys.contains("KeyW") || s.pressed_keys.contains("W") {
            vy -= 1.0;
        }
        if s.pressed_keys.contains("KeyS") || s.pressed_keys.contains("S") {
            vy += 1.0;
        }
        if s.pressed_keys.contains("KeyA") || s.pressed_keys.contains("A") {
            vx -= 1.0;
        }
        if s.pressed_keys.contains("KeyD") || s.pressed_keys.contains("D") {
            vx += 1.0;
        }

        let mut pkts = Vec::new();
        if vx == 0.0 && vy == 0.0 {
            if s.wasd_down {
                pkts.extend(Self::touch_up(s, "wasd"));
                s.wasd_down = false;
            }
            return pkts;
        }

        let len = (vx * vx + vy * vy).sqrt();
        vx /= len;
        vy /= len;

        let sprint = (s.pressed_keys.contains("ShiftLeft") || s.pressed_keys.contains("LeftShift")) && vy < -0.5;
        let radius = wasd.radius * (if sprint { 1.45 } else { 1.0 });
        let aspect = (s.phone_w as f64) / (s.phone_h.max(1) as f64);
        let tx = norm_x(s.phone_w, (wasd.x + vx * radius).clamp(0.01, 0.99));
        let ty = norm_y(s.phone_h, (wasd.y + vy * radius * aspect).clamp(0.01, 0.99));

        if !s.wasd_down {
            pkts.extend(Self::touch_down_norm(s, "wasd", wasd.x, wasd.y));
            s.wasd_down = true;
        }
        pkts.extend(Self::touch_move_px(s, "wasd", tx, ty));
        pkts
    }

    fn start_free_locked(s: &mut EngineState, node: Option<&KeyNode>) -> Vec<Vec<u8>> {
        let Some(n) = node.cloned().or_else(|| find_active_by_type(&s.profile, KeyNodeType::FreeLook).cloned()) else {
            return Vec::new();
        };
        s.free_accum_x = 0.0;
        s.free_accum_y = 0.0;
        if !s.free_down {
            s.free_down = true;
            Self::touch_down_norm(s, "freelook", n.x, n.y)
        } else {
            Vec::new()
        }
    }

    fn end_free_locked(s: &mut EngineState) -> Option<Vec<Vec<u8>>> {
        if !s.free_down {
            return None;
        }
        s.free_down = false;
        Some(Self::touch_up(s, "freelook"))
    }

    fn end_aim_locked(s: &mut EngineState) -> Option<Vec<Vec<u8>>> {
        if !s.aim_down {
            return None;
        }
        s.aim_down = false;
        Some(Self::touch_up(s, "aim"))
    }

    fn release_all_locked(s: &mut EngineState) -> Vec<Vec<u8>> {
        s.pressed_keys.clear();
        s.wasd_down = false;
        s.aim_down = false;
        s.free_down = false;
        s.free_look_held = false;
        s.scope_held = false;
        s.fire_held = false;
        s.rapid_fire_active = false;
        let drained = s.allocator.release_all();
        s.active_positions.clear();
        let w = s.phone_w;
        let h = s.phone_h;
        drained
            .into_iter()
            .map(|(_, id)| encode_inject_touch_event(TouchAction::Up, id, (w / 2) as i32, (h / 2) as i32, w, h, 0.0, 0, 0))
            .collect()
    }

    fn touch_down_norm(s: &mut EngineState, tag: &str, nx: f64, ny: f64) -> Vec<Vec<u8>> {
        Self::touch_down_px(s, tag, norm_x(s.phone_w, nx), norm_y(s.phone_h, ny))
    }

    fn touch_move_norm(s: &mut EngineState, tag: &str, nx: f64, ny: f64) -> Vec<Vec<u8>> {
        Self::touch_move_px(s, tag, norm_x(s.phone_w, nx), norm_y(s.phone_h, ny))
    }

    fn touch_down_px(s: &mut EngineState, tag: &str, x: i32, y: i32) -> Vec<Vec<u8>> {
        let Some(id) = s.allocator.acquire(tag) else {
            return Vec::new();
        };
        s.active_positions.insert(tag.to_string(), (x, y));
        vec![encode_inject_touch_event(TouchAction::Down, id, x, y, s.phone_w, s.phone_h, 1.0, 0, 0)]
    }

    fn touch_move_px(s: &mut EngineState, tag: &str, x: i32, y: i32) -> Vec<Vec<u8>> {
        let Some(id) = s.allocator.get(tag) else {
            return Vec::new();
        };
        s.active_positions.insert(tag.to_string(), (x, y));
        vec![encode_inject_touch_event(TouchAction::Move, id, x, y, s.phone_w, s.phone_h, 1.0, 0, 0)]
    }

    fn touch_up(s: &mut EngineState, tag: &str) -> Vec<Vec<u8>> {
        let Some(id) = s.allocator.release(tag) else {
            return Vec::new();
        };
        let (x, y) = s
            .active_positions
            .remove(tag)
            .unwrap_or(((s.phone_w / 2) as i32, (s.phone_h / 2) as i32));
        vec![encode_inject_touch_event(TouchAction::Up, id, x, y, s.phone_w, s.phone_h, 0.0, 0, 0)]
    }
}

pub fn default_profiles() -> Vec<KeymapProfile> {
    vec![pubg_preset(), free_fire_preset(), codm_preset(), moba_preset()]
}

pub fn pubg_preset() -> KeymapProfile {
    let mut scenes = HashMap::new();
    scenes.insert("F1".into(), "Combat".into());
    scenes.insert("F2".into(), "Vehicle".into());
    scenes.insert("F3".into(), "Loot".into());

    KeymapProfile {
        id: "pubg".into(),
        name: "PUBG Mobile (Pro 20:9)".into(),
        active_scene: "Combat".into(),
        scene_hotkeys: scenes,
        nodes: vec![
            node("wasd", "WASD", KeyNodeType::Wasd, "KeyW", 0.16, 0.72, 0.095, "Global"),
            node("aim", "AIM", KeyNodeType::Aim, "ControlLeft", 0.68, 0.45, 0.055, "Global"),
            node("fire", "FIRE", KeyNodeType::Fire, "MouseLeft", 0.86, 0.72, 0.055, "Combat"),
            node("scope", "SCOPE", KeyNodeType::Scope, "MouseRight", 0.92, 0.56, 0.045, "Combat"),
            node("eye", "EYE", KeyNodeType::FreeLook, "AltLeft", 0.80, 0.24, 0.038, "Combat"),
            node("jump", "Jump", KeyNodeType::Tap, "Space", 0.93, 0.75, 0.035, "Combat"),
            node("crouch", "Crouch", KeyNodeType::Tap, "KeyC", 0.85, 0.86, 0.035, "Combat"),
            node("prone", "Prone", KeyNodeType::Tap, "KeyZ", 0.92, 0.89, 0.035, "Combat"),
            node("reload", "Reload", KeyNodeType::Tap, "KeyR", 0.74, 0.88, 0.035, "Combat"),
            node("peekL", "Peek L", KeyNodeType::Tap, "KeyQ", 0.14, 0.36, 0.032, "Combat"),
            node("peekR", "Peek R", KeyNodeType::Tap, "KeyE", 0.21, 0.36, 0.032, "Combat"),
            node("bag", "Bag", KeyNodeType::Tap, "Tab", 0.09, 0.87, 0.035, "Global"),
            node("loot", "Loot", KeyNodeType::Tap, "KeyF", 0.65, 0.56, 0.035, "Global"),
            node("gun1", "Gun 1", KeyNodeType::Tap, "Digit1", 0.44, 0.88, 0.035, "Combat"),
            node("gun2", "Gun 2", KeyNodeType::Tap, "Digit2", 0.56, 0.88, 0.035, "Combat"),
            node("heal", "Heal", KeyNodeType::Tap, "Digit4", 0.29, 0.88, 0.032, "Combat"),
        ],
    }
}

pub fn free_fire_preset() -> KeymapProfile {
    let mut p = pubg_preset();
    p.id = "freefire".into();
    p.name = "Free Fire (Pro)".into();
    p
}

pub fn codm_preset() -> KeymapProfile {
    let mut p = pubg_preset();
    p.id = "codm".into();
    p.name = "COD Mobile (Pro)".into();
    p
}

pub fn moba_preset() -> KeymapProfile {
    let mut scenes = HashMap::new();
    scenes.insert("F1".into(), "Combat".into());
    KeymapProfile {
        id: "moba".into(),
        name: "Mobile Legends / MOBA".into(),
        active_scene: "Combat".into(),
        scene_hotkeys: scenes,
        nodes: vec![
            node("wasd", "Move", KeyNodeType::Wasd, "KeyW", 0.15, 0.72, 0.095, "Global"),
            node("atk", "Attack", KeyNodeType::Tap, "Space", 0.90, 0.78, 0.055, "Combat"),
            node("sk1", "Skill 1", KeyNodeType::MobaSkill, "KeyQ", 0.77, 0.80, 0.05, "Combat"),
            node("sk2", "Skill 2", KeyNodeType::MobaSkill, "KeyW", 0.82, 0.64, 0.05, "Combat"),
            node("ult", "Ultimate", KeyNodeType::MobaSkill, "KeyR", 0.90, 0.54, 0.05, "Combat"),
        ],
    }
}

fn node(id: &str, label: &str, kind: KeyNodeType, key: &str, x: f64, y: f64, radius: f64, scene: &str) -> KeyNode {
    KeyNode {
        id: id.into(),
        label: label.into(),
        kind,
        trigger_key: key.into(),
        secondary_key: None,
        x,
        y,
        end_x: None,
        end_y: None,
        radius,
        scene: scene.into(),
        rapid_fire_hz: 12,
        macro_steps: Vec::new(),
    }
}

fn norm_x(w: u16, nx: f64) -> i32 {
    (nx * (w as f64)).round().clamp(1.0, (w.max(2) - 1) as f64) as i32
}

fn norm_y(h: u16, ny: f64) -> i32 {
    (ny * (h as f64)).round().clamp(1.0, (h.max(2) - 1) as f64) as i32
}

fn eq_key(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn is_wasd_or_sprint(code: &str) -> bool {
    matches!(
        code,
        "KeyW" | "KeyA" | "KeyS" | "KeyD" | "W" | "A" | "S" | "D" | "ShiftLeft" | "LeftShift"
    )
}

fn find_active_by_type(profile: &KeymapProfile, kind: KeyNodeType) -> Option<&KeyNode> {
    profile.nodes.iter().find(|n| {
        n.kind == kind && (n.scene.eq_ignore_ascii_case(&profile.active_scene) || n.scene.eq_ignore_ascii_case("Global"))
    })
}

fn find_active_by_trigger<'a>(profile: &'a KeymapProfile, key: &str) -> Option<&'a KeyNode> {
    profile.nodes.iter().find(|n| {
        (n.scene.eq_ignore_ascii_case(&profile.active_scene) || n.scene.eq_ignore_ascii_case("Global"))
            && (eq_key(&n.trigger_key, key) || n.secondary_key.as_deref().is_some_and(|s| eq_key(s, key)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocator_reuses_released_slots_without_collision() {
        let mut alloc = PointerAllocator::default();
        let a = alloc.acquire("wasd").unwrap();
        let b = alloc.acquire("aim").unwrap();
        assert_ne!(a, b);
        assert_eq!(alloc.release("wasd"), Some(a));
        assert_eq!(alloc.acquire("fire"), Some(a));
    }

    #[test]
    fn wasd_and_aim_recenter_smoothly_with_balanced_up() {
        let out = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
        let out_c = out.clone();
        let engine = KeymapEngine::new(pubg_preset(), MouseSettings::default(), 2400, 1080, Arc::new(move |p| out_c.lock().push(p)));

        assert!(engine.handle_key_down("KeyW"));
        assert!(engine.handle_key_down("ControlLeft"));
        assert!(engine.is_aim_locked());
        for _ in 0..35 {
            engine.handle_raw_mouse_delta(40, 0);
        }
        engine.release_all();

        let pkts = out.lock();
        assert!(pkts.len() > 5);
        for p in pkts.iter() {
            assert_eq!(p.len(), 32);
        }
        let downs: HashSet<i64> = pkts
            .iter()
            .filter(|p| p[1] == 0)
            .map(|p| i64::from_be_bytes(p[2..10].try_into().unwrap()))
            .collect();
        let ups: HashSet<i64> = pkts
            .iter()
            .filter(|p| p[1] == 1)
            .map(|p| i64::from_be_bytes(p[2..10].try_into().unwrap()))
            .collect();
        assert!(downs.is_subset(&ups));
    }
}
