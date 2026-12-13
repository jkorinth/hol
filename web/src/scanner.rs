// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Adding items by barcode: camera scanning where the browser has a
//! `BarcodeDetector`, typing the number everywhere else. Known barcodes add
//! the existing item; unknown ones are looked up in the product database.

use hol_core::{EntryId, EntryOp, ItemId, ItemOp, ListId, suggest};
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{HtmlVideoElement, MediaStream, MediaStreamConstraints};

use crate::api::{self, Product};
use crate::i18n::texts;
use crate::sync::Sync;
use crate::use_sync;

const FORMATS: [&str; 4] = ["ean_13", "ean_8", "upc_a", "upc_e"];

#[derive(Clone, PartialEq)]
enum Phase {
    Input,
    LookingUp,
    Found(Product),
    Unknown(String),
}

/// Adds `item` to `list`.
fn add_entry(sync: Sync, list: ListId, item: ItemId) {
    sync.apply(EntryOp::Add {
        id: EntryId::new(),
        list,
        item,
        quantity: None,
        note: String::new(),
    });
}

/// Creates an item for a scanned product and puts it on the list. The
/// product image is imported in the background.
fn create(sync: Sync, list: ListId, name: &str, product: Option<Product>, barcode: String) {
    let name = name.trim().to_owned();
    if name.is_empty() {
        return;
    }
    let id = ItemId::new();
    let category = sync
        .replica
        .with_untracked(|r| suggest::category(r.view(), &name));
    sync.apply(ItemOp::Create { id, name, category });
    sync.apply(ItemOp::SetBarcode {
        id,
        barcode: Some(barcode.clone()),
    });
    if let Some(p) = &product {
        let details: Vec<&str> = [p.brand.as_deref(), p.quantity.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        if !details.is_empty() {
            sync.apply(ItemOp::SetDetails {
                id,
                details: details.join(" · "),
            });
        }
    }
    add_entry(sync, list, id);
    if product.is_some_and(|p| p.image) {
        spawn_local(async move {
            if let Ok(image) = api::import_image(&barcode, texts().lang).await {
                sync.apply(ItemOp::SetImage {
                    id,
                    image: Some(image),
                });
            }
        });
    }
}

/// Camera stream and the native detector, if the browser has one.
#[derive(Clone)]
struct Camera {
    stream: MediaStream,
    detector: Option<JsValue>,
}

impl Camera {
    fn stop(&self) {
        for track in self.stream.get_tracks() {
            if let Ok(t) = track.dyn_into::<web_sys::MediaStreamTrack>() {
                t.stop();
            }
        }
    }
}

fn stop(camera: StoredValue<Option<Camera>, LocalStorage>) {
    if let Some(c) = camera.try_update_value(Option::take).flatten() {
        c.stop();
    }
}

/// Why the camera is not used.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NoCamera {
    /// Browsers allow cameras only on HTTPS or localhost.
    Insecure,
    Denied,
}

fn barcode_detector() -> Option<JsValue> {
    let class = js_sys::Reflect::get(&window(), &"BarcodeDetector".into()).ok()?;
    let class: js_sys::Function = class.dyn_into().ok()?;
    let formats = js_sys::Array::new();
    for f in FORMATS {
        formats.push(&f.into());
    }
    let options = js_sys::Object::new();
    js_sys::Reflect::set(&options, &"formats".into(), &formats).ok()?;
    js_sys::Reflect::construct(&class, &js_sys::Array::of1(&options)).ok()
}

async fn start_camera(video: &HtmlVideoElement) -> Result<Camera, NoCamera> {
    if !window().is_secure_context() {
        return Err(NoCamera::Insecure);
    }
    let devices = window()
        .navigator()
        .media_devices()
        .map_err(|_| NoCamera::Insecure)?;
    let constraints = MediaStreamConstraints::new();
    let video_opts = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&video_opts, &"facingMode".into(), &"environment".into());
    constraints.set_video(&video_opts);
    let promise = devices
        .get_user_media_with_constraints(&constraints)
        .map_err(|_| NoCamera::Denied)?;
    let stream: MediaStream = JsFuture::from(promise)
        .await
        .ok()
        .and_then(|s| s.dyn_into().ok())
        .ok_or(NoCamera::Denied)?;
    video.set_src_object(Some(&stream));
    let _ = video.play();
    Ok(Camera {
        stream,
        detector: barcode_detector(),
    })
}

/// The first barcode the native detector sees in the current video frame.
async fn detect_native(detector: &JsValue, video: &HtmlVideoElement) -> Option<String> {
    let detect: js_sys::Function = js_sys::Reflect::get(detector, &"detect".into())
        .ok()?
        .dyn_into()
        .ok()?;
    let promise: js_sys::Promise = detect.call1(detector, video).ok()?.dyn_into().ok()?;
    let found: js_sys::Array = JsFuture::from(promise).await.ok()?.dyn_into().ok()?;
    let first = found.get(0);
    js_sys::Reflect::get(&first, &"rawValue".into())
        .ok()?
        .as_string()
}

/// Width frames are scaled to for decoding in WebAssembly.
const DECODE_WIDTH: u32 = 800;

/// Decodes the current video frame in WebAssembly.
fn detect_wasm(video: &HtmlVideoElement) -> Option<String> {
    let (vw, vh) = (video.video_width(), video.video_height());
    if vw == 0 || vh == 0 {
        return None;
    }
    let w = vw.min(DECODE_WIDTH);
    let h = u32::try_from(u64::from(vh) * u64::from(w) / u64::from(vw)).ok()?;
    let canvas: web_sys::HtmlCanvasElement =
        document().create_element("canvas").ok()?.dyn_into().ok()?;
    canvas.set_width(w);
    canvas.set_height(h);
    let ctx: web_sys::CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    ctx.draw_image_with_html_video_element_and_dw_and_dh(video, 0.0, 0.0, w.into(), h.into())
        .ok()?;
    let data = ctx
        .get_image_data(0.0, 0.0, w.into(), h.into())
        .ok()?
        .data();
    crate::barcode::decode(crate::barcode::luma(&data), w, h)
}

async fn detect(camera: &Camera, video: &HtmlVideoElement) -> Option<String> {
    match &camera.detector {
        Some(d) => detect_native(d, video).await,
        None => detect_wasm(video),
    }
}

#[component]
pub fn Scanner(list: ListId, open: RwSignal<bool>) -> impl IntoView {
    let t = texts();
    let sync = use_sync();
    let code = RwSignal::new(String::new());
    let name = RwSignal::new(String::new());
    let phase = RwSignal::new(Phase::Input);
    let camera_on = RwSignal::new(false);
    let no_camera = RwSignal::new(None::<NoCamera>);
    let video = NodeRef::<leptos::html::Video>::new();
    let camera = StoredValue::new_local(None::<Camera>);
    let close = move || open.set(false);

    let handle = move |barcode: String| {
        let barcode: String = barcode.chars().filter(char::is_ascii_digit).collect();
        if barcode.is_empty() {
            return;
        }
        code.set(barcode.clone());
        let known = sync
            .replica
            .with_untracked(|r| suggest::item_by_barcode(r.view(), &barcode));
        if let Some(item) = known {
            add_entry(sync, list, item);
            close();
            return;
        }
        phase.set(Phase::LookingUp);
        spawn_local(async move {
            match api::lookup(&barcode, t.lang).await {
                Ok(Some(p)) => {
                    name.set(p.name.clone().unwrap_or_default());
                    phase.set(Phase::Found(p));
                }
                Ok(None) => phase.set(Phase::Unknown(barcode)),
                Err(e) => {
                    let msg = match e {
                        api::ApiError::Server(m) => m,
                        _ => t.not_found.into(),
                    };
                    sync.error.set(Some(msg));
                    phase.set(Phase::Unknown(barcode));
                }
            }
        });
    };

    // Start the camera once the video element exists, and scan until a code
    // is found or the dialog closes.
    Effect::new(move || {
        let Some(el) = video.get() else { return };
        spawn_local(async move {
            // The dialog may close while this runs, disposing its signals:
            // only the `try_` accessors are safe after an await.
            let c = match start_camera(&el).await {
                Ok(c) => c,
                Err(reason) => {
                    no_camera.try_set(Some(reason));
                    return;
                }
            };
            // Returns the value if the dialog closed while the camera
            // started; turn it off again.
            if let Some(Some(c)) = camera.try_set_value(Some(c)) {
                c.stop();
                return;
            }
            camera_on.try_set(true);
            loop {
                sleep(300).await;
                if open.try_get_untracked() != Some(true)
                    || phase.try_get_untracked() != Some(Phase::Input)
                {
                    break;
                }
                let Some(c) = camera.try_get_value().flatten() else {
                    break;
                };
                if let Some(found) = detect(&c, &el).await {
                    if phase.try_get_untracked().is_some() {
                        handle(found);
                    }
                    break;
                }
            }
            stop(camera);
            camera_on.try_set(false);
        });
    });
    on_cleanup(move || stop(camera));

    let submit_code = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        handle(code.get_untracked());
    };
    let submit_name = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let product = match phase.get_untracked() {
            Phase::Found(p) => Some(p),
            _ => None,
        };
        create(
            sync,
            list,
            &name.get_untracked(),
            product,
            code.get_untracked(),
        );
        close();
    };

    view! {
        <div class="overlay" on:click=move |_| close()>
            <div class="dialog scanner" on:click=|ev| ev.stop_propagation()>
                <h2>{t.scan}</h2>
                <video
                    node_ref=video
                    class:hidden=move || !camera_on.get()
                    autoplay
                    muted
                    playsinline
                ></video>
                <p class="muted">{t.scan_hint}</p>
                {move || {
                    no_camera
                        .get()
                        .map(|reason| {
                            let text = match reason {
                                NoCamera::Insecure => t.camera_insecure,
                                NoCamera::Denied => t.camera_denied,
                            };
                            view! { <p class="muted camera-note">{text}</p> }
                        })
                }}
                <form class="add-named" on:submit=submit_code>
                    <input
                        type="text"
                        inputmode="numeric"
                        autocomplete="off"
                        placeholder=t.barcode
                        aria-label=t.barcode
                        bind:value=code
                    />
                    <button type="submit">{t.look_up}</button>
                </form>
                {move || match phase.get() {
                    Phase::Input => None,
                    Phase::LookingUp => Some(view! { <p class="muted">{t.looking_up}</p> }.into_any()),
                    Phase::Found(p) => {
                        let details: Vec<String> = [p.brand.clone(), p.quantity.clone()]
                            .into_iter()
                            .flatten()
                            .collect();
                        Some(
                            view! {
                                <form class="product" on:submit=submit_name>
                                    <label>
                                        {t.name}
                                        <input type="text" required bind:value=name />
                                    </label>
                                    <p class="muted">{details.join(" · ")}</p>
                                    <button type="submit" class="primary">
                                        {t.add}
                                    </button>
                                </form>
                            }
                                .into_any(),
                        )
                    }
                    Phase::Unknown(_) => Some(
                        view! {
                            <form class="product" on:submit=submit_name>
                                <p class="muted">{t.not_found}</p>
                                <label>
                                    {t.name}
                                    <input type="text" required bind:value=name />
                                </label>
                                <button type="submit" class="primary">
                                    {t.add}
                                </button>
                            </form>
                        }
                            .into_any(),
                    ),
                }}
                <div class="actions">
                    <button on:click=move |_| close()>{t.cancel}</button>
                </div>
            </div>
        </div>
    }
}

/// Waits without blocking the page.
async fn sleep(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
    });
    let _ = JsFuture::from(promise).await;
}
