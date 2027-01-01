//! MONOPOLY 3D browser client (stage 3).
//!
//! The full desktop state machine (start menu, local + network play, lobby,
//! trade/build/mortgage menus, house rules, shoutbox) runs in wasm through
//! the shared lib::app::frame(). DOM events are translated into the
//! platform-neutral Input the desktop shell feeds as well, so both clients
//! behave identically; frame() output is blitted to a <canvas>.

use std::cell::UnsafeCell;

use js_sys::Uint8ClampedArray;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::*;
use web_sys::{
    CanvasRenderingContext2d, ClipboardEvent, HtmlCanvasElement, ImageData, KeyboardEvent, MouseEvent,
};

use monopoly3d_lib::app::{frame, App, Input, Key, H, W};
use monopoly3d_lib::render;

const FB_W: usize = W;
const FB_H: usize = H;

struct Shell {
    app: App,
    sc: render::Scene,
    fb: Vec<u32>,
    zbuf: Vec<f32>,
    // RGBA scratch buffer, reused every frame (allocating ~5 MB per tick
    // at 60 fps is needless pressure on the wasm heap)
    rgba: Vec<u8>,
    ctx: CanvasRenderingContext2d,
    canvas: HtmlCanvasElement,
    // input latches, drained into an Input each frame
    chars: Vec<char>,
    pressed: Vec<Key>,
    held: Vec<Key>,
    clicked: bool,
    mouse_down: bool,
    paste: Option<String>,
    mouse: Option<(i64, i64)>,
    last_ms: f64,
    status: String,
    // keep the registered closures (and their captured state) alive
    cbs: Vec<JsValue>,
}

thread_local! {
    static SHELL: UnsafeCell<Option<Shell>> = const { UnsafeCell::new(None) };
}

/// The shell is a single-threaded singleton: wasm gives exactly one thread,
/// so an UnsafeCell replaces a RefCell here. The RefCell version could wedge
/// for good: a panic or trap inside one frame left the borrow flag set (wasm
/// traps skip Rust destructors), every later frame then failed to borrow and
/// the client froze solid - dead clicks, stuck status line. With no borrow
/// flag there is nothing to wedge: a mid-frame trap costs that one frame.
///
/// # Safety
/// No two `&mut Shell` may exist at once. True by construction: the only
/// callers are browser callbacks (event handlers, the tick interval), which
/// run sequentially, and nothing inside `frame()` calls back into here.
fn with_shell(f: impl FnOnce(&mut Shell)) {
    SHELL.with(|s| {
        if let Some(sh) = unsafe { &mut *s.get() }.as_mut() {
            f(sh);
        }
    });
}

fn set_status(s: &str) {
    if let Some(window) = web_sys::window() {
        if let Some(doc) = window.document() {
            if let Some(el) = doc.get_element_by_id("status") {
                let _ = el.set_text_content(Some(s));
            }
        }
    }
}

fn js_function(v: &JsValue) -> Option<js_sys::Function> {
    v.dyn_ref::<js_sys::Function>().cloned()
}

fn listen(target: &web_sys::EventTarget, kind: &str, cb: &JsValue) -> Result<(), JsValue> {
    let f = js_function(cb).ok_or_else(|| JsValue::from_str("callback is not a function"))?;
    target.add_event_listener_with_callback(kind, &f)
}

/// Any web-sys object -> EventTarget (the interface that owns listeners).
fn as_target<T: JsCast + Clone>(o: &T) -> Result<web_sys::EventTarget, JsValue> {
    o.clone().dyn_into::<web_sys::EventTarget>().map_err(Into::into)
}

/// DOM key name -> neutral Key. None for keys the game ignores.
fn key_of(k: &str) -> Option<Key> {
    Some(match k {
        "ArrowLeft" => Key::Left,
        "ArrowRight" => Key::Right,
        "ArrowUp" => Key::Up,
        "ArrowDown" => Key::Down,
        "Enter" => Key::Enter,
        "Escape" => Key::Escape,
        "Backspace" => Key::Backspace,
        "Tab" => Key::Tab,
        " " => Key::Space,
        "=" => Key::Equal,
        "-" => Key::Minus,
        "Control" => Key::Ctrl,
        "1" => Key::Key1,
        "2" => Key::Key2,
        "3" => Key::Key3,
        "4" => Key::Key4,
        _ => {
            let c = k.chars().next()?;
            if !c.is_ascii_alphabetic() {
                return None;
            }
            match k.to_ascii_uppercase().as_str() {
                "A" => Key::A,
                "B" => Key::B,
                "C" => Key::C,
                "E" => Key::E,
                "H" => Key::H,
                "J" => Key::J,
                "K" => Key::K,
                "M" => Key::M,
                "N" => Key::N,
                "P" => Key::P,
                "T" => Key::T,
                "U" => Key::U,
                "V" => Key::V,
                "X" => Key::X,
                "Y" => Key::Y,
                _ => return None,
            }
        }
    })
}

fn on_keydown(ev: &KeyboardEvent) {
    // Ctrl+V / Cmd+V: the browser owns the shortcut, but the game's paste
    // path is keyed on seeing Ctrl+V together with the paste event, so
    // inject both keys here; the payload arrives via the paste listener.
    if (ev.ctrl_key() || ev.meta_key()) && ev.key().eq_ignore_ascii_case("v") {
        // NOTE: no prevent_default here - the browser must still run its
        // default paste so the dedicated paste event fires with the text
        with_shell(|s| {
            s.pressed.push(Key::Ctrl);
            s.pressed.push(Key::V);
            if !s.held.contains(&Key::Ctrl) {
                s.held.push(Key::Ctrl);
            }
            if !s.held.contains(&Key::V) {
                s.held.push(Key::V);
            }
        });
        return;
    }
    // other browser shortcuts (Ctrl+R, Ctrl+W ...) stay the browser's business
    if ev.ctrl_key() || ev.meta_key() || ev.alt_key() {
        return;
    }
    let k = ev.key();
    let single = k.chars().count() == 1;
    let neutral = key_of(&k);
    if neutral.is_some() || single {
        ev.prevent_default();
    }
    if single {
        if let Some(c) = k.chars().next() {
            with_shell(|s| s.chars.push(c));
        }
    }
    if let Some(nk) = neutral {
        with_shell(|s| {
            s.pressed.push(nk);
            if !s.held.contains(&nk) {
                s.held.push(nk);
            }
        });
    }
}

fn on_keyup(ev: &KeyboardEvent) {
    // a synthetic Ctrl+V latch must survive until the frame consumes it,
    // even if the keys are released between two frames
    if (ev.ctrl_key() || ev.meta_key()) && ev.key().eq_ignore_ascii_case("v") {
        return;
    }
    if let Some(nk) = key_of(&ev.key()) {
        with_shell(|s| s.held.retain(|k| *k != nk));
    }
}

/// Client coords -> framebuffer pixels (the canvas is CSS-scaled).
fn fb_pos(ev: &MouseEvent) -> Option<(i64, i64)> {
    let canvas = {
        let mut held = None;
        with_shell(|s| held = Some(s.canvas.clone()));
        match held {
            Some(c) => c,
            None => return None,
        }
    };
    let el = canvas.dyn_into::<web_sys::Element>().ok()?;
    let r = el.get_bounding_client_rect();
    if r.width() <= 0.0 || r.height() <= 0.0 {
        return None;
    }
    let x = ((ev.client_x() as f64 - r.left()) * (FB_W as f64 / r.width())) as i64;
    let y = ((ev.client_y() as f64 - r.top()) * (FB_H as f64 / r.height())) as i64;
    let inside = (0..FB_W as i64).contains(&x) && (0..FB_H as i64).contains(&y);
    with_shell(|s| s.mouse = if inside { Some((x, y)) } else { None });
    if inside { Some((x, y)) } else { None }
}

fn on_mousemove(ev: &MouseEvent) {
    fb_pos(ev);
}

fn on_mousedown(ev: &MouseEvent) {
    if ev.button() == 0 {
        fb_pos(ev);
        with_shell(|s| {
            s.clicked = true;
            s.mouse_down = true;
        });
    }
}

fn on_mouseup(_ev: &MouseEvent) {
    with_shell(|s| s.mouse_down = false);
}

fn on_mouseleave(_ev: &MouseEvent) {
    // losing the pointer ends any board drag too
    with_shell(|s| {
        s.mouse = None;
        s.mouse_down = false;
    });
}

fn on_paste(ev: &ClipboardEvent) {
    if let Some(cd) = ev.clipboard_data() {
        if let Ok(t) = cd.get_data("text") {
            if !t.is_empty() {
                with_shell(|s| s.paste = Some(t));
            }
        }
    }
}

/// One frame: drain latches into an Input, run the shared state machine,
/// blit, refresh the status line.
fn tick() {
    with_shell(|s| {
        let now = web_sys::window()
            .and_then(|w| w.performance())
            .map(|p| p.now())
            .unwrap_or(0.0);
        let dt = if s.last_ms <= 0.0 {
            0.016
        } else {
            (((now - s.last_ms) / 1000.0).clamp(0.0, 0.1)) as f32
        };
        s.last_ms = now;

        let mut inp = Input {
            chars: std::mem::take(&mut s.chars),
            pressed: std::mem::take(&mut s.pressed),
            held: s.held.clone(),
            clicked: std::mem::replace(&mut s.clicked, false),
            mouse_down: s.mouse_down,
            paste: s.paste.take(),
            mouse: s.mouse,
        };
        // wasm has no std clock: hand the shell's wall-clock to the lib so
        // game seeding never touches the panicking SystemTime path
        monopoly3d_lib::feed_wall_ms(now);
        frame(&mut s.app, dt, &mut inp, &mut s.fb, &mut s.zbuf, &mut s.sc);

        // framebuffer is 0xRRGGBB; the canvas wants RGBA bytes (scratch reused)
        for (i, p) in s.fb.iter().enumerate() {
            let j = i * 4;
            s.rgba[j] = (p >> 16) as u8;
            s.rgba[j + 1] = (p >> 8) as u8;
            s.rgba[j + 2] = *p as u8;
            s.rgba[j + 3] = 255;
        }
        let arr = Uint8ClampedArray::from(s.rgba.as_slice());
        if let Ok(img) = ImageData::new_with_js_u8_clamped_array(&arr, FB_W as u32) {
            let _ = s.ctx.put_image_data(&img, 0.0, 0.0);
        }

        // status line: mirror the app's own network status text
        let want = if s.app.net.status.is_empty() {
            "playing - menus and board are drawn in the canvas above".to_string()
        } else if s.app.net.status_err {
            format!("! {}", s.app.net.status)
        } else {
            s.app.net.status.clone()
        };
        if want != s.status {
            s.status = want.clone();
            set_status(&want);
        }
    });
}

/// Boot the client into the given <canvas>: full state machine + input.
#[wasm_bindgen]
pub fn start(canvas: HtmlCanvasElement) -> Result<(), JsValue> {
    // route Rust panics to the browser console with file:line - on wasm the
    // default handler only shows an anonymous "RuntimeError: unreachable"
    std::panic::set_hook(Box::new(|info| {
        let payload = info.payload();
        let msg = payload
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<panic>".to_string());
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "?".to_string());
        web_sys::console::error_1(&JsValue::from_str(&format!("PANIC @ {}: {}", loc, msg)));
    }));

    canvas.set_width(FB_W as u32);
    canvas.set_height(FB_H as u32);
    let ctx = canvas
        .get_context("2d")?
        .ok_or_else(|| JsValue::from_str("canvas has no 2d context"))?
        .dyn_into::<CanvasRenderingContext2d>()?;

    let mut sc = render::Scene::new();
    SHELL.with(|slot| {
        // SAFETY: single-threaded wasm; nothing else references the shell yet
        unsafe {
        *slot.get() = Some(Shell {
            app: App::fresh(),
            sc,
            fb: vec![0u32; FB_W * FB_H],
            zbuf: vec![f32::MAX; FB_W * FB_H],
            rgba: vec![0u8; FB_W * FB_H * 4],
            ctx,
            canvas: canvas.clone(),
            chars: Vec::new(),
            pressed: Vec::new(),
            held: Vec::new(),
            clicked: false,
            mouse_down: false,
            paste: None,
            mouse: None,
            last_ms: 0.0,
            status: String::new(),
            cbs: Vec::new(),
        });
        }
    });

    let window = web_sys::window().ok_or_else(|| JsValue::from_str("no window"))?;
    let win_target = as_target(&window)?;

    // keyboard / paste listeners on the window
    let kd = Closure::wrap(Box::new(|ev: KeyboardEvent| on_keydown(&ev)) as Box<dyn FnMut(KeyboardEvent)>);
    let kv = kd.into_js_value();
    with_shell(|s| s.cbs.push(kv.clone()));
    listen(&win_target, "keydown", &kv)?;
    let ku = Closure::wrap(Box::new(|ev: KeyboardEvent| on_keyup(&ev)) as Box<dyn FnMut(KeyboardEvent)>);
    let kuv = ku.into_js_value();
    with_shell(|s| s.cbs.push(kuv.clone()));
    listen(&win_target, "keyup", &kuv)?;
    let pe = Closure::wrap(Box::new(|ev: ClipboardEvent| on_paste(&ev)) as Box<dyn FnMut(ClipboardEvent)>);
    let pev = pe.into_js_value();
    with_shell(|s| s.cbs.push(pev.clone()));
    listen(&win_target, "paste", &pev)?;

    // mouse lives on the canvas element
    let canvas_el: HtmlCanvasElement = {
        let mut held = None;
        with_shell(|s| held = Some(s.canvas.clone()));
        held.expect("shell initialised above")
    };
    let cv_target = as_target(&canvas_el)?;
    let kinds: [(&str, u8); 4] = [
        ("mousemove", 0),
        ("mousedown", 1),
        ("mouseleave", 2),
        ("mouseup", 3),
    ];
    for (kind, which) in kinds {
        let cb = Closure::wrap(Box::new(move |ev: MouseEvent| match which {
            0 => on_mousemove(&ev),
            1 => on_mousedown(&ev),
            2 => on_mouseleave(&ev),
            _ => on_mouseup(&ev),
        }) as Box<dyn FnMut(MouseEvent)>);
        let v = cb.into_js_value();
        with_shell(|s| s.cbs.push(v.clone()));
        listen(&cv_target, kind, &v)?;
    }

    // fixed ~60 fps driver
    let tick_cb = Closure::wrap(Box::new(|| tick()) as Box<dyn FnMut()>);
    let tv = tick_cb.into_js_value();
    with_shell(|s| s.cbs.push(tv.clone()));
    let f = js_function(&tv).ok_or_else(|| JsValue::from_str("tick is not a function"))?;
    window.set_interval_with_callback_and_timeout_and_arguments(&f, 16, &js_sys::Array::new())?;

    with_shell(|s| {
        s.last_ms = web_sys::window()
            .and_then(|w| w.performance())
            .map(|p| p.now())
            .unwrap_or(0.0);
    });
    // In the browser the server that serves THIS page is (almost always)
    // the server the player is looking for: prefill its host:port into the
    // addr field so CONNECT works with zero typing. On file:// the host is
    // empty and there is nothing sensible to prefill.
    let loc = window.location();
    let proto = loc.protocol().unwrap_or_default();
    let host = loc.host().unwrap_or_default();
    if (proto == "http:" || proto == "https:") && !host.is_empty() {
        with_shell(|s| {
            if s.app.net.addr.trim().is_empty() {
                s.app.net.addr = host;
            }
        });
    }
    set_status(&format!("ready - client v{} - the menu is live: click and type",
        env!("CARGO_PKG_VERSION")));
    Ok(())
}
