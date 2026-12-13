//! Headless mission runner for Lodolite Brix `.json` missions via `wasmtime`.

use serde_json::Value;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use wasmtime::{Engine, Instance, Module, Store};

const HOME_BUTTON: (i32, i32) = (22, 16);

fn drawer_coords(slot: &str) -> Option<(i32, i32)> {
    match slot {
        "system" => Some((76, 78)),
        "calc" => Some((76, 160)),
        "files" => Some((76, 242)),
        "mines" => Some((76, 324)),
        "checkers" => Some((76, 406)),
        "chess" => Some((76, 488)),
        _ => None,
    }
}

struct WasmVm {
    name: String,
    store: Store<()>,
    instance: Instance,
    width: i32,
    height: i32,
    mp_seat: u32,
    mp_match_id: u32,
    mp_game: Option<String>,
}

impl WasmVm {
    fn instantiate(
        engine: &Engine,
        module: &Module,
        name: String,
        w: i32,
        h: i32,
    ) -> Result<Self, String> {
        let mut store = Store::new(engine, ());
        let instance = Instance::new(&mut store, module, &[])
            .map_err(|e| format!("failed to instantiate wasm for {name}: {e}"))?;
        let mut vm = Self {
            name,
            store,
            instance,
            width: w,
            height: h,
            mp_seat: 0,
            mp_match_id: 0,
            mp_game: None,
        };
        let init_ok = vm.call_i32_2("app_init", w, h)?;
        if init_ok == 0 {
            return Err(format!("app_init({w}, {h}) failed for {}", vm.name));
        }
        if vm.has_export("app_width") {
            vm.width = vm.call_i32_0("app_width")?;
        }
        if vm.has_export("app_height") {
            vm.height = vm.call_i32_0("app_height")?;
        }
        Ok(vm)
    }

    fn has_export(&mut self, name: &str) -> bool {
        self.instance.get_func(&mut self.store, name).is_some()
    }

    fn call_i32_0(&mut self, name: &str) -> Result<i32, String> {
        let func = self
            .instance
            .get_typed_func::<(), i32>(&mut self.store, name)
            .map_err(|e| format!("missing/invalid export {name}: {e}"))?;
        func.call(&mut self.store, ())
            .map_err(|e| format!("trap in {name}: {e}"))
    }

    fn call_i32_2(&mut self, name: &str, a: i32, b: i32) -> Result<i32, String> {
        let func = self
            .instance
            .get_typed_func::<(i32, i32), i32>(&mut self.store, name)
            .map_err(|e| format!("missing/invalid export {name}: {e}"))?;
        func.call(&mut self.store, (a, b))
            .map_err(|e| format!("trap in {name}: {e}"))
    }

    fn call_ignore(&mut self, name: &str, args: &[wasmtime::Val]) -> Result<(), String> {
        let func = self
            .instance
            .get_func(&mut self.store, name)
            .ok_or_else(|| format!("missing export {name}"))?;
        let n_res = func.ty(&self.store).results().len();
        let mut results = vec![wasmtime::Val::I32(0); n_res];
        func.call(&mut self.store, args, &mut results)
            .map_err(|e| format!("trap in {name}: {e}"))
    }

    fn call_void_0(&mut self, name: &str) -> Result<(), String> {
        self.call_ignore(name, &[])
    }

    fn call_void_1(&mut self, name: &str, a: i32) -> Result<(), String> {
        self.call_ignore(name, &[wasmtime::Val::I32(a)])
    }

    fn call_void_2(&mut self, name: &str, a: i32, b: i32) -> Result<(), String> {
        self.call_ignore(name, &[wasmtime::Val::I32(a), wasmtime::Val::I32(b)])
    }

    fn call_void_4(&mut self, name: &str, a: i32, b: i32, c: i32, d: i32) -> Result<(), String> {
        self.call_ignore(
            name,
            &[
                wasmtime::Val::I32(a),
                wasmtime::Val::I32(b),
                wasmtime::Val::I32(c),
                wasmtime::Val::I32(d),
            ],
        )
    }

    fn call_void_5(
        &mut self,
        name: &str,
        a: i32,
        b: i32,
        c: i32,
        d: i32,
        e: i32,
    ) -> Result<(), String> {
        self.call_ignore(
            name,
            &[
                wasmtime::Val::I32(a),
                wasmtime::Val::I32(b),
                wasmtime::Val::I32(c),
                wasmtime::Val::I32(d),
                wasmtime::Val::I32(e),
            ],
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn call_void_6(
        &mut self,
        name: &str,
        a: i32,
        b: i32,
        c: i32,
        d: i32,
        e: i32,
        f: i32,
    ) -> Result<(), String> {
        self.call_ignore(
            name,
            &[
                wasmtime::Val::I32(a),
                wasmtime::Val::I32(b),
                wasmtime::Val::I32(c),
                wasmtime::Val::I32(d),
                wasmtime::Val::I32(e),
                wasmtime::Val::I32(f),
            ],
        )
    }

    fn fb_pixel_rgb(&mut self, x: i32, y: i32) -> Result<(u8, u8, u8), String> {
        let fb_ptr = if self.has_export("app_fb_ptr") {
            self.call_i32_0("app_fb_ptr")? as usize
        } else {
            self.call_i32_0("app_framebuffer")? as usize
        };
        let memory = self
            .instance
            .get_memory(&mut self.store, "memory")
            .ok_or_else(|| "missing wasm memory export".to_string())?;
        let data = memory.data(&self.store);
        let off = fb_ptr + ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        if off + 3 >= data.len() {
            return Err(format!("framebuffer offset {off} out of bounds"));
        }
        Ok((data[off], data[off + 1], data[off + 2]))
    }
}

/// Summary of running a single mission.
#[derive(Debug, Clone)]
pub struct MissionReport {
    pub id: String,
    pub steps_executed: usize,
    pub asserts_passed: usize,
    pub asserts_failed: usize,
    pub failures: Vec<String>,
}

/// Discover `ldlt_brix_web.wasm` if not explicitly provided.
pub fn discover_wasm(hint: Option<&Path>) -> Result<PathBuf, String> {
    if let Ok(env_path) = env::var("LDLT_BRIX_WASM") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Ok(p);
        }
    }
    let mut candidates = Vec::new();
    if let Some(h) = hint {
        let mut cur = if h.is_file() { h.parent() } else { Some(h) };
        while let Some(dir) = cur {
            candidates.push(dir.join("target/wasm32-unknown-unknown/release/ldlt_brix_web.wasm"));
            candidates.push(dir.join("ldlt_brix_web.wasm"));
            cur = dir.parent();
        }
    }
    if let Ok(cwd) = env::current_dir() {
        candidates.push(cwd.join("target/wasm32-unknown-unknown/release/ldlt_brix_web.wasm"));
        candidates.push(
            cwd.join("../ldlt-brix/target/wasm32-unknown-unknown/release/ldlt_brix_web.wasm"),
        );
    }
    for c in candidates {
        if c.is_file() {
            return Ok(c);
        }
    }
    Err("could not locate ldlt_brix_web.wasm; pass --wasm <path> or set LDLT_BRIX_WASM".to_string())
}

fn resolve_vm_index(vms: &[WasmVm], target_vm: Option<&str>, for_boot: bool) -> Option<usize> {
    let Some(t_raw) = target_vm else {
        return if vms.is_empty() { None } else { Some(0) };
    };
    if t_raw == "active" {
        return if vms.is_empty() { None } else { Some(0) };
    }
    let t = t_raw.to_ascii_lowercase();
    let idx = match t.as_str() {
        "p1" | "seat1" | "seat-1" | "vm-01" | "vm1" => Some(0),
        "p2" | "seat2" | "seat-2" | "vm-02" | "vm2" => Some(1),
        "p3" | "seat3" | "seat-3" | "vm-03" | "vm3" => Some(2),
        "p4" | "seat4" | "seat-4" | "vm-04" | "vm4" => Some(3),
        _ => None,
    };
    if let Some(i) = idx {
        return if i < vms.len() { Some(i) } else { None };
    }
    if let Some(pos) = vms.iter().position(|v| v.name.eq_ignore_ascii_case(&t)) {
        return Some(pos);
    }
    if for_boot || vms.is_empty() {
        None
    } else {
        Some(0)
    }
}

fn relay_moves(
    vms: &mut [WasmVm],
    source_idx: usize,
    chess_seq: &mut HashMap<u32, u32>,
) -> Result<(), String> {
    let match_id = vms[source_idx].mp_match_id;
    if match_id == 0 {
        return Ok(());
    }
    let seat = vms[source_idx].mp_seat;
    let game = vms[source_idx].mp_game.clone();
    match game.as_deref() {
        Some("checkers") => {
            if !vms[source_idx].has_export("app_checkers_tx_pending") {
                return Ok(());
            }
            while vms[source_idx].call_i32_0("app_checkers_tx_pending")? > 0 {
                let lo = vms[source_idx].call_i32_0("app_checkers_take_tx_lo")?;
                let hi = vms[source_idx].call_i32_0("app_checkers_take_tx_hi")?;
                let seq = vms[source_idx].call_i32_0("app_checkers_seq")?;
                for (i, peer) in vms.iter_mut().enumerate() {
                    if i != source_idx
                        && peer.mp_match_id == match_id
                        && peer.has_export("app_checkers_apply_rx")
                    {
                        peer.call_void_5("app_checkers_apply_rx", seq, seat as i32, 1, lo, hi)?;
                    }
                }
            }
        }
        Some("mines") => {
            if !vms[source_idx].has_export("app_mines_tx_pending")
                || !vms[source_idx].has_export("app_mines_take_tx")
            {
                return Ok(());
            }
            while vms[source_idx].call_i32_0("app_mines_tx_pending")? > 0 {
                let packed = vms[source_idx].call_i32_0("app_mines_take_tx")? as u32;
                let action = (packed & 0xff) as i32;
                let cell = ((packed >> 8) & 0xff) as i32;
                let tx_seat = ((packed >> 16) & 0xff) as i32;
                let eff_seat = if tx_seat != 0 {
                    tx_seat
                } else if seat != 0 {
                    seat as i32
                } else {
                    1
                };
                let max_strikes_raw = ((packed >> 24) & 0xff) as i32;
                let max_strikes = if max_strikes_raw != 0 {
                    max_strikes_raw
                } else {
                    1
                };
                let seed = if vms[source_idx].has_export("app_mines_seed") {
                    vms[source_idx].call_i32_0("app_mines_seed")?
                } else {
                    42
                };
                let seq = if vms[source_idx].has_export("app_mines_seq") {
                    vms[source_idx].call_i32_0("app_mines_seq")?
                } else {
                    1
                };
                for (i, peer) in vms.iter_mut().enumerate() {
                    if i != source_idx
                        && peer.mp_match_id == match_id
                        && peer.has_export("app_mines_apply_rx")
                    {
                        peer.call_void_6(
                            "app_mines_apply_rx",
                            seq,
                            eff_seat,
                            action,
                            cell,
                            seed,
                            max_strikes,
                        )?;
                    }
                }
            }
        }
        Some("chess") => {
            if !vms[source_idx].has_export("app_chess_tx_pending")
                || !vms[source_idx].has_export("app_chess_take_tx")
            {
                return Ok(());
            }
            while vms[source_idx].call_i32_0("app_chess_tx_pending")? > 0 {
                let word = vms[source_idx].call_i32_0("app_chess_take_tx")? as u32;
                let action = (word & 0x0f) as i32;
                let promo = ((word >> 4) & 0x07) as i32;
                let tx_seat = ((word >> 8) & 0xff) as i32;
                let eff_seat = if tx_seat != 0 {
                    tx_seat
                } else if seat != 0 {
                    seat as i32
                } else {
                    1
                };
                let from = ((word >> 16) & 0xff) as i32;
                let to = ((word >> 24) & 0xff) as i32;
                let seq = if vms[source_idx].has_export("app_chess_seq") {
                    vms[source_idx].call_i32_0("app_chess_seq")? as u32
                } else {
                    let next = chess_seq.get(&match_id).copied().unwrap_or(0) + 1;
                    chess_seq.insert(match_id, next);
                    next
                };
                for (i, peer) in vms.iter_mut().enumerate() {
                    if i != source_idx
                        && peer.mp_match_id == match_id
                        && peer.has_export("app_chess_apply_rx")
                    {
                        peer.call_void_6(
                            "app_chess_apply_rx",
                            seq as i32,
                            eff_seat,
                            action,
                            from,
                            to,
                            promo,
                        )?;
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn get_vm_hash(vm: &mut WasmVm, kind: Option<&str>) -> Result<u32, String> {
    match kind {
        Some("checkers") if vm.has_export("app_checkers_state_hash") => {
            Ok(vm.call_i32_0("app_checkers_state_hash")? as u32)
        }
        Some("chess") if vm.has_export("app_chess_state_hash") => {
            Ok(vm.call_i32_0("app_chess_state_hash")? as u32)
        }
        _ => {
            if vm.has_export("app_render") {
                vm.call_void_0("app_render")?;
            }
            if vm.has_export("app_fb_hash") {
                Ok(vm.call_i32_0("app_fb_hash")? as u32)
            } else {
                Ok(0)
            }
        }
    }
}

fn tick_all_vms(vms: &mut [WasmVm]) -> Result<(), String> {
    for vm in vms.iter_mut() {
        if vm.has_export("app_checkers_ai_pending")
            && vm.call_i32_0("app_checkers_ai_pending")? > 0
            && vm.has_export("app_checkers_step_ai")
        {
            vm.call_void_0("app_checkers_step_ai")?;
        }
        if vm.has_export("app_chess_ai_pending")
            && vm.call_i32_0("app_chess_ai_pending")? > 0
            && vm.has_export("app_chess_step_ai")
        {
            vm.call_void_0("app_chess_step_ai")?;
        }
        if vm.has_export("app_tick") {
            vm.call_void_0("app_tick")?;
        }
    }
    Ok(())
}

/// Run a single `.json` mission file against `module`.
pub fn run_mission_file(
    engine: &Engine,
    module: &Module,
    mission_path: &Path,
) -> Result<MissionReport, String> {
    let raw = fs::read_to_string(mission_path)
        .map_err(|e| format!("failed to read {}: {e}", mission_path.display()))?;
    let doc: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("invalid json in {}: {e}", mission_path.display()))?;
    let id = doc
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let steps = doc
        .get("steps")
        .and_then(|v| v.as_array())
        .ok_or_else(|| format!("missing `steps` array in {}", mission_path.display()))?;

    let mut vms: Vec<WasmVm> = Vec::new();
    let mut chess_seq: HashMap<u32, u32> = HashMap::new();
    let mut asserts_passed = 0usize;
    let mut asserts_failed = 0usize;
    let mut failures = Vec::new();

    for (step_idx, s) in steps.iter().enumerate() {
        let action = s.get("action").and_then(|v| v.as_str()).unwrap_or("");
        let target_vm = s.get("targetVm").and_then(|v| v.as_str());
        let desc = s.get("desc").and_then(|v| v.as_str()).unwrap_or(action);

        if action == "boot" {
            let opts = s.get("opts");
            let name = opts
                .and_then(|o| o.get("name"))
                .and_then(|v| v.as_str())
                .or(target_vm)
                .map(|n| n.to_string());
            let mut idx = resolve_vm_index(&vms, target_vm, true);
            if idx.is_none() && vms.len() == 1 && vms[0].name == "vm-01" && name.is_some() {
                idx = Some(0);
            }
            let w = opts
                .and_then(|o| o.get("width"))
                .and_then(|v| v.as_i64())
                .map(|v| v as i32)
                .or_else(|| idx.map(|i| vms[i].width))
                .unwrap_or(800);
            let h = opts
                .and_then(|o| o.get("height"))
                .and_then(|v| v.as_i64())
                .map(|v| v as i32)
                .or_else(|| idx.map(|i| vms[i].height))
                .unwrap_or(600);

            if let Some(i) = idx {
                let vm_name = name.unwrap_or_else(|| vms[i].name.clone());
                vms[i] = WasmVm::instantiate(engine, module, vm_name, w, h)?;
            } else {
                let vm_name = name.unwrap_or_else(|| format!("vm-0{}", vms.len() + 1));
                let vm = WasmVm::instantiate(engine, module, vm_name, w, h)?;
                vms.push(vm);
            }
            continue;
        }

        if action == "wait" {
            tick_all_vms(&mut vms)?;
            continue;
        }

        if action == "setSplitView"
            || action == "assertState"
            || action == "snapshot"
            || action == "splitSnapshot"
        {
            continue;
        }

        let Some(vm_idx) = resolve_vm_index(&vms, target_vm, false) else {
            continue;
        };

        match action {
            "openApp" => {
                if let Some(slot) = s.get("slot").and_then(|v| v.as_str()) {
                    if let Some((cx, cy)) = drawer_coords(slot) {
                        vms[vm_idx].call_void_2("app_click", HOME_BUTTON.0, HOME_BUTTON.1)?;
                        vms[vm_idx].call_void_2("app_click", cx, cy)?;
                    }
                }
            }
            "click" => {
                if let (Some(x), Some(y)) = (
                    s.get("x").and_then(|v| v.as_i64()),
                    s.get("y").and_then(|v| v.as_i64()),
                ) {
                    vms[vm_idx].call_void_2("app_click", x as i32, y as i32)?;
                    relay_moves(&mut vms, vm_idx, &mut chess_seq)?;
                }
            }
            "key" => {
                if let Some(code) = s.get("code").and_then(|v| v.as_i64()) {
                    let mods = s.get("mods").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    if vms[vm_idx].has_export("app_key_mods") {
                        vms[vm_idx].call_void_2("app_key_mods", code as i32, mods)?;
                    } else if vms[vm_idx].has_export("app_key") {
                        vms[vm_idx].call_void_1("app_key", code as i32)?;
                    }
                    relay_moves(&mut vms, vm_idx, &mut chess_seq)?;
                }
            }
            "seedMines" => {
                let seed = s.get("seed").and_then(|v| v.as_i64()).unwrap_or(42) as i32;
                let max_strikes = s.get("maxStrikes").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
                let enabled = s.get("enabled").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                if vms[vm_idx].has_export("app_mines_set_mp") {
                    vms[vm_idx].call_void_5(
                        "app_mines_set_mp",
                        enabled,
                        1,
                        1,
                        seed,
                        max_strikes,
                    )?;
                }
            }
            "clickCell" => {
                if let (Some(row), Some(col)) = (
                    s.get("row").and_then(|v| v.as_i64()),
                    s.get("col").and_then(|v| v.as_i64()),
                ) {
                    let row = row as i32;
                    let col = col as i32;
                    let mut click_x = None;
                    let mut click_y = None;
                    if vms[vm_idx].has_export("app_semantic_coord") {
                        let cell_id = row * 8 + col;
                        let packed =
                            vms[vm_idx].call_i32_2("app_semantic_coord", 4, cell_id)? as u32;
                        if packed != 0 {
                            click_x = Some((packed >> 16) as i32);
                            click_y = Some((packed & 0xFFFF) as i32);
                        }
                    }
                    let cx = click_x.unwrap_or(134 + col * 76 + 36);
                    let cy = click_y.unwrap_or(32 + 42 + row * 76 + 36);
                    vms[vm_idx].call_void_2("app_click", cx, cy)?;
                    relay_moves(&mut vms, vm_idx, &mut chess_seq)?;
                }
            }
            "clickSquare" => {
                let mut sq_id = s.get("id").and_then(|v| v.as_i64()).map(|v| v as i32);
                if sq_id.is_none() {
                    if let Some(sq) = s.get("square").and_then(|v| v.as_str()) {
                        let bytes = sq.as_bytes();
                        if bytes.len() >= 2 {
                            let file = (bytes[0].to_ascii_lowercase() as i32) - (b'a' as i32);
                            let rank = (bytes[1] as i32) - (b'1' as i32);
                            if (0..8).contains(&file) && (0..8).contains(&rank) {
                                sq_id = Some(rank * 8 + file);
                            }
                        }
                    }
                }
                if let Some(id_val) = sq_id {
                    let mut click_x = s.get("x").and_then(|v| v.as_i64()).map(|v| v as i32);
                    let mut click_y = s.get("y").and_then(|v| v.as_i64()).map(|v| v as i32);
                    if vms[vm_idx].has_export("app_semantic_coord") {
                        let kind = if s.get("game").and_then(|v| v.as_str()) == Some("checkers") {
                            3
                        } else {
                            2
                        };
                        let packed =
                            vms[vm_idx].call_i32_2("app_semantic_coord", kind, id_val)? as u32;
                        if packed != 0 {
                            click_x = Some((packed >> 16) as i32);
                            click_y = Some((packed & 0xFFFF) as i32);
                        }
                    }
                    if let (Some(cx), Some(cy)) = (click_x, click_y) {
                        vms[vm_idx].call_void_2("app_click", cx, cy)?;
                        relay_moves(&mut vms, vm_idx, &mut chess_seq)?;
                    }
                }
            }
            "configureMatch" => {
                let game = s
                    .get("game")
                    .and_then(|v| v.as_str())
                    .unwrap_or("checkers")
                    .to_string();
                let match_id = s.get("matchId").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
                let seat = s.get("seat").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
                let difficulty = s.get("difficulty").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
                vms[vm_idx].mp_game = Some(game.clone());
                vms[vm_idx].mp_match_id = match_id;
                vms[vm_idx].mp_seat = seat;
                match game.as_str() {
                    "checkers" if vms[vm_idx].has_export("app_checkers_set_mp") => {
                        vms[vm_idx].call_void_4(
                            "app_checkers_set_mp",
                            1,
                            match_id as i32,
                            seat as i32,
                            difficulty,
                        )?;
                    }
                    "chess" if vms[vm_idx].has_export("app_chess_set_mp") => {
                        vms[vm_idx].call_void_4(
                            "app_chess_set_mp",
                            1,
                            match_id as i32,
                            seat as i32,
                            difficulty,
                        )?;
                    }
                    "mines" if vms[vm_idx].has_export("app_mines_set_mp") => {
                        let seed = s.get("seed").and_then(|v| v.as_i64()).unwrap_or(42) as i32;
                        let max_strikes =
                            s.get("maxStrikes").and_then(|v| v.as_i64()).unwrap_or(1) as i32;
                        vms[vm_idx].call_void_5(
                            "app_mines_set_mp",
                            1,
                            match_id as i32,
                            seat as i32,
                            seed,
                            max_strikes,
                        )?;
                    }
                    _ => {}
                }
            }
            "assert" => {
                let Some(atype) = s.get("assertType").and_then(|v| v.as_str()) else {
                    continue;
                };
                let expected = s.get("expected").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                if atype == "mines_p1_score_gt" || atype == "mines_p2_score_gt" {
                    let fn_name = if atype == "mines_p1_score_gt" {
                        "app_mines_p1_score"
                    } else {
                        "app_mines_p2_score"
                    };
                    let actual = if vms[vm_idx].has_export(fn_name) {
                        vms[vm_idx].call_i32_0(fn_name)?
                    } else {
                        0
                    };
                    if actual > expected {
                        asserts_passed += 1;
                    } else {
                        asserts_failed += 1;
                        failures.push(format!(
                            "step {step_idx} ({desc}): expected > {expected}, got {actual}"
                        ));
                    }
                } else {
                    let is_not = atype.ends_with("_not");
                    let base = atype.strip_suffix("_not").unwrap_or(atype);
                    let app_prefixed = format!("app_{base}");
                    let fn_name = if vms[vm_idx].has_export(base) {
                        base.to_string()
                    } else if vms[vm_idx].has_export(&app_prefixed) {
                        app_prefixed
                    } else {
                        asserts_failed += 1;
                        failures.push(format!("step {step_idx} ({desc}): missing export {base}"));
                        continue;
                    };
                    let actual = vms[vm_idx].call_i32_0(&fn_name)?;
                    let pass = if is_not {
                        actual != expected
                    } else {
                        actual == expected
                    };
                    if pass {
                        asserts_passed += 1;
                    } else {
                        asserts_failed += 1;
                        failures.push(format!(
                            "step {step_idx} ({desc}): expected {}{expected}, got {actual}",
                            if is_not { "not " } else { "" }
                        ));
                    }
                }
            }
            "assertStatus" => {
                let expected = s.get("status").and_then(|v| v.as_str()).unwrap_or("");
                let mut actual = "UNKNOWN";
                let sel = if vms[vm_idx].has_export("app_selected") {
                    vms[vm_idx].call_i32_0("app_selected")?
                } else {
                    0
                };
                if sel == 4 {
                    if vms[vm_idx].has_export("app_render") {
                        vms[vm_idx].call_void_0("app_render")?;
                    }
                    let (r, g, b) = vms[vm_idx].fb_pixel_rgb(626, 110)?;
                    actual = if r > 200 && g > 150 && b > 150 {
                        "EXPLODED"
                    } else {
                        "PLAYING"
                    };
                }
                if actual == expected {
                    asserts_passed += 1;
                } else {
                    asserts_failed += 1;
                    failures.push(format!(
                        "step {step_idx} ({desc}): expected status '{expected}', got '{actual}'"
                    ));
                }
            }
            "assertTurn" => {
                let expected_seat = s.get("seat").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                let actual_turn = match vms[vm_idx].mp_game.as_deref() {
                    Some("chess") => vms[vm_idx].call_i32_0("app_chess_turn")?,
                    Some("mines") => vms[vm_idx].call_i32_0("app_mines_turn")?,
                    _ => vms[vm_idx].call_i32_0("app_checkers_turn")?,
                };
                if actual_turn == expected_seat {
                    asserts_passed += 1;
                } else {
                    asserts_failed += 1;
                    failures.push(format!(
                        "step {step_idx} ({desc}): expected seat {expected_seat}, got {actual_turn}"
                    ));
                }
            }
            "assertHash" => {
                let kind = s.get("kind").and_then(|v| v.as_str());
                let current_hash = get_vm_hash(&mut vms[vm_idx], kind)?;
                if let Some(peer_name) = s.get("compareToVm").and_then(|v| v.as_str()) {
                    if let Some(peer_idx) = resolve_vm_index(&vms, Some(peer_name), false) {
                        let peer_hash = get_vm_hash(&mut vms[peer_idx], kind)?;
                        if current_hash == peer_hash {
                            asserts_passed += 1;
                        } else {
                            asserts_failed += 1;
                            failures.push(format!(
                                "step {step_idx} ({desc}): {} (0x{current_hash:08x}) != {peer_name} (0x{peer_hash:08x})",
                                vms[vm_idx].name
                            ));
                        }
                    } else {
                        asserts_failed += 1;
                        failures.push(format!(
                            "step {step_idx} ({desc}): peer VM `{peer_name}` not found"
                        ));
                    }
                } else if let Some(exp) = s.get("expectedHash").and_then(|v| v.as_u64()) {
                    if current_hash == exp as u32 {
                        asserts_passed += 1;
                    } else {
                        asserts_failed += 1;
                        failures.push(format!(
                            "step {step_idx} ({desc}): expected 0x{:08x}, got 0x{current_hash:08x}",
                            exp as u32
                        ));
                    }
                }
            }
            _ => {}
        }
        tick_all_vms(&mut vms)?;
    }

    Ok(MissionReport {
        id,
        steps_executed: steps.len(),
        asserts_passed,
        asserts_failed,
        failures,
    })
}

/// Run either a single `.json` mission file or a directory containing `manifest.json`.
pub fn run_missions(path: &Path, wasm_path: Option<&Path>) -> Result<Vec<MissionReport>, String> {
    let wasm = match wasm_path {
        Some(p) => p.to_path_buf(),
        None => discover_wasm(Some(path))?,
    };
    let engine = Engine::default();
    let module = Module::from_file(&engine, &wasm)
        .map_err(|e| format!("failed to load wasm {}: {e}", wasm.display()))?;

    let mut mission_files = Vec::new();
    if path.is_dir() {
        let manifest_path = path.join("manifest.json");
        let raw = fs::read_to_string(&manifest_path)
            .map_err(|e| format!("failed to read {}: {e}", manifest_path.display()))?;
        let entries: Vec<Value> = serde_json::from_str(&raw)
            .map_err(|e| format!("invalid manifest {}: {e}", manifest_path.display()))?;
        for entry in entries {
            if let Some(file) = entry.get("file").and_then(|v| v.as_str()) {
                mission_files.push(path.join(file));
            }
        }
    } else {
        mission_files.push(path.to_path_buf());
    }

    let mut reports = Vec::with_capacity(mission_files.len());
    for file in mission_files {
        reports.push(run_mission_file(&engine, &module, &file)?);
    }
    Ok(reports)
}
