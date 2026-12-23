//! MONOPOLY 3D browser client (stage 2 skeleton).
//!
//! Renders the board with the exact same software renderer the desktop
//! client uses, into a <canvas>, and connects to the game server's
//! WebSocket on the same host:port. Full UI (menus, lobby, input) comes
//! in stage 3 - this stage proves the whole pipe: wasm engine, canvas
//! pixels, and the WebSocket to the authoritative server.

use std::cell::RefCell;

use js_sys::Uint8ClampedArray;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, ImageData, MessageEvent, WebSocket};

use monopoly3d_lib::game::{Game, Kind};
use monopoly3d_lib::{render, scene};

const W: u32 = 1280;
const H: u32 = 800;

#[allow(dead_code)] // fields are read from stage 3 on
struct App {
    game: Game,
    cam: render::Camera,
    scene: render::Scene,
    fb: Vec<u32>,
    zbuf: Vec<f32>,
    ctx: CanvasRenderingContext2d,
    status: String,
    // Keep the WebSocket callbacks alive for the whole session.
    f_open: JsValue,
    f_msg: JsValue,
    f_err: JsValue,
    ws: Option<WebSocket>,
}

thread_local! {
    static APP: RefCell<Option<App>> = RefCell::new(None);
}

fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|a| {
        if let Some(app) = a.borrow_mut().as_mut() {
            f(app);
        }
    });
}

/// Update the status line shown under the canvas.
fn set_status(s: &str) {
    with_app(|app| app.status = s.to_string());
    if let Some(window) = web_sys::window() {
        if let Some(doc) = window.document() {
            if let Some(el) = doc.get_element_by_id("status") {
                let _ = el.set_text_content(Some(s));
            }
        }
    }
}

impl App {
    fn draw(&mut self) {
        render::render(
            &mut self.fb,
            &mut self.zbuf,
            &self.cam,
            &self.scene,
            scene::board_textures(),
            W as usize,
            H as usize,
        );
        // framebuffer is 0xRRGGBB; the canvas wants RGBA bytes
        let mut rgba = vec![0u8; (W * H) as usize * 4];
        for (i, p) in self.fb.iter().enumerate() {
            let j = i * 4;
            rgba[j] = (p >> 16) as u8;
            rgba[j + 1] = (p >> 8) as u8;
            rgba[j + 2] = *p as u8;
            rgba[j + 3] = 255;
        }
        let arr = Uint8ClampedArray::from(rgba.as_slice());
        if let Ok(img) = ImageData::new_with_js_u8_clamped_array(&arr, W) {
            let _ = self.ctx.put_image_data(&img, 0.0, 0.0);
        }
    }
}

/// Boot the client into the given <canvas>: render the board once, then
/// open the WebSocket to the server that served this page.
#[wasm_bindgen]
pub fn start(canvas: HtmlCanvasElement) -> Result<(), JsValue> {
    canvas.set_width(W);
    canvas.set_height(H);
    let ctx = canvas
        .get_context("2d")?
        .ok_or_else(|| JsValue::from_str("canvas has no 2d context"))?
        .dyn_into::<CanvasRenderingContext2d>()?;

    // A small local game just to have something to draw; the real state
    // will arrive from server snapshots in stage 3.
    let game = Game::new([Kind::Human, Kind::Ai, Kind::Ai, Kind::Ai], 2, 42);
    let mut sc = render::Scene::new();
    scene::build_scene(&mut sc, &game);
    let cam = render::Camera::orbit([0.0, 0.0, 0.0], 14.5, 42.0, 28.0);

    let onopen = Closure::wrap(
        Box::new(|| set_status("connected - listening for game events")) as Box<dyn FnMut()>,
    );
    let onmessage = Closure::wrap(Box::new(|ev: MessageEvent| {
        let txt = ev.data().as_string().unwrap_or_else(|| "[binary frame]".to_string());
        let tag = serde_json::from_str::<serde_json::Value>(&txt)
            .ok()
            .and_then(|v| v.get("t").and_then(|t| t.as_str().map(str::to_string)))
            .unwrap_or_else(|| "?".to_string());
        set_status(&format!("server -> {} ({} bytes)", tag, txt.len()));
    }) as Box<dyn FnMut(MessageEvent)>);
    let onerror = Closure::wrap(Box::new(move |_e: JsValue| {
        set_status("websocket error - is the game server running?");
    }) as Box<dyn FnMut(JsValue)>);

    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            game,
            cam,
            scene: sc,
            fb: vec![0u32; (W * H) as usize],
            zbuf: vec![0f32; (W * H) as usize],
            ctx,
            status: String::new(),
            f_open: onopen.into_js_value(),
            f_msg: onmessage.into_js_value(),
            f_err: onerror.into_js_value(),
            ws: None,
        });
    });

    set_status("booting client...");
    with_app(|app| app.draw());

    // Connect to the game server on the same host that served this page.
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("no window"))?;
    let host = window.location().host()?;
    let url = format!("ws://{}/", host);
    let ws = WebSocket::new(&url)?;
    ws.set_binary_type(web_sys::BinaryType::Arraybuffer);
    APP.with(|a| {
        let mut binding = a.borrow_mut();
        let app = binding.as_mut().unwrap();
        let f = |v: &JsValue| v.dyn_ref::<js_sys::Function>().cloned();
        let (fo, fm, fe) = (f(&app.f_open), f(&app.f_msg), f(&app.f_err));
        ws.set_onopen(fo.as_ref());
        ws.set_onmessage(fm.as_ref());
        ws.set_onerror(fe.as_ref());
        app.ws = Some(ws);
    });
    set_status("connecting...");
    Ok(())
}
