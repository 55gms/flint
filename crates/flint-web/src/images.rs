//! `ImageDecoder` on the browser's decoders: `createImageBitmap`, drawn to
//! an `OffscreenCanvas` and read back as premultiplied RGBA.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use flint_core::bitmap::{ImageDecoder, Rgba8Image, merge_alpha, premultiply};
use flint_core::library::CharacterId;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

/// Pictures decoded side by side. A movie can ask for a hundred at once, and
/// each takes several times its pixels in memory until it is done.
const AT_ONCE: usize = 4;

struct Job {
    id: CharacterId,
    jpeg: Vec<u8>,
    alpha: Option<Vec<u8>>,
}

#[derive(Default)]
struct Shared {
    done: RefCell<Vec<(CharacterId, Rgba8Image)>>,
    waiting: RefCell<VecDeque<Job>>,
    running: Cell<usize>,
}

#[derive(Default)]
pub struct WebImageDecoder(Rc<Shared>);

/// Works through the waiting jobs, one after another.
async fn work(shared: Rc<Shared>) {
    loop {
        let Some(job) = shared.waiting.borrow_mut().pop_front() else {
            break;
        };
        let img = match decode(job.jpeg).await {
            Ok(mut img) => {
                if let Some(a) = job.alpha {
                    merge_alpha(&mut img, &a);
                }
                img
            }
            Err(_) => failed(),
        };
        shared.done.borrow_mut().push((job.id, img));
    }
    shared.running.set(shared.running.get() - 1);
}

/// Frees a buffer nothing uses any more without waiting for the garbage
/// collector, where the browser can.
fn free(buffer: &js_sys::ArrayBuffer) {
    if let Ok(f) = js_sys::Reflect::get(buffer, &"transfer".into()) {
        if let Some(f) = f.dyn_ref::<js_sys::Function>() {
            let _ = f.call1(buffer, &0.into());
        }
    }
}

fn failed() -> Rgba8Image {
    Rgba8Image { width: 0, height: 0, premultiplied: Vec::new() }
}

async fn decode(bytes: Vec<u8>) -> Result<Rgba8Image, JsValue> {
    let array = js_sys::Uint8Array::from(bytes.as_slice());
    let parts = js_sys::Array::of1(&array);
    let blob = web_sys::Blob::new_with_u8_array_sequence(&parts)?;
    let opts = web_sys::ImageBitmapOptions::new();
    opts.set_color_space_conversion(web_sys::ColorSpaceConversion::None);
    opts.set_premultiply_alpha(web_sys::PremultiplyAlpha::None);
    let global: web_sys::Window = js_sys::global().unchecked_into();
    let promise = global.create_image_bitmap_with_blob_and_image_bitmap_options(&blob, &opts)?;
    let bitmap: web_sys::ImageBitmap = JsFuture::from(promise).await?.unchecked_into();
    let (w, h) = (bitmap.width(), bitmap.height());
    let canvas = web_sys::OffscreenCanvas::new(w, h)?;
    let ctx_opts = js_sys::Object::new();
    js_sys::Reflect::set(&ctx_opts, &"willReadFrequently".into(), &true.into())?;
    let ctx: web_sys::OffscreenCanvasRenderingContext2d = canvas
        .get_context_with_context_options("2d", &ctx_opts)?
        .ok_or_else(|| JsValue::from_str("no 2d context"))?
        .unchecked_into();
    ctx.draw_image_with_image_bitmap(&bitmap, 0.0, 0.0)?;
    bitmap.close();
    let data = ctx.get_image_data(0.0, 0.0, w as f64, h as f64)?;
    let pixels: js_sys::Uint8ClampedArray = js_sys::Reflect::get(&data, &"data".into())?.unchecked_into();
    let mut px = pixels.to_vec();
    free(&pixels.buffer());
    canvas.set_width(0);
    premultiply(&mut px);
    Ok(Rgba8Image { width: w, height: h, premultiplied: px })
}

impl ImageDecoder for WebImageDecoder {
    fn decode_jpeg(&mut self, id: CharacterId, jpeg: Vec<u8>, alpha: Option<Vec<u8>>) {
        let shared = &self.0;
        shared.waiting.borrow_mut().push_back(Job { id, jpeg, alpha });
        if shared.running.get() < AT_ONCE {
            shared.running.set(shared.running.get() + 1);
            wasm_bindgen_futures::spawn_local(work(shared.clone()));
        }
    }

    fn poll(&mut self) -> Vec<(CharacterId, Rgba8Image)> {
        std::mem::take(&mut *self.0.done.borrow_mut())
    }
}
