//! "Pesquisar com Google" and "Imprimir" from the capture overlay.
//!
//! Search: Google Lens has no public API, but its upload page takes a plain multipart
//! form (`encoded_image`), the same one Chrome posts. Kadro writes a small local page
//! that holds the image and posts that form as soon as the default browser opens it,
//! so the image goes only to Google, with the user's own browser session.
//!
//! Print: a small Kadro window shows the image sized for the page and opens the
//! system print dialog (WKWebView on macOS, WebView2 on Windows, WebKitGTK on Linux).

use std::sync::Mutex;

use image::{codecs::jpeg::JpegEncoder, imageops, DynamicImage, RgbaImage};
use tauri::{
    ipc::Request, AppHandle, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};
use tauri_plugin_opener::OpenerExt;

use crate::{capture, history};

const PRINT_LABEL: &str = "print";
/// Lens works on the image's content: a smaller copy uploads faster and is plenty.
const SEARCH_MAX_SIDE: u32 = 1600;
const LENS_UPLOAD: &str = "https://lens.google.com/v3/upload";

/// The PNG shown in the print window, served at `kadro://localhost/p/<nonce>`.
#[derive(Default)]
pub struct PrintState(Mutex<Option<Vec<u8>>>);

pub fn serve_print<R: Runtime>(app: &AppHandle<R>) -> Option<Vec<u8>> {
    app.state::<PrintState>().0.lock().unwrap().clone()
}

#[tauri::command]
pub async fn search_selection(
    app: AppHandle,
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<(), String> {
    let img = capture::compose(&app, &window, &request)?;
    capture::close_all(&app);
    history::add(&app, img.clone());

    let jpeg = search_jpeg(&img)?;
    let page = lens_page(&jpeg);
    // One file, rewritten each time, in the app's cache folder: it holds the capture.
    let dir = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("pesquisar-google.html");
    std::fs::write(&path, page).map_err(|e| format!("não foi possível preparar a busca: {e}"))?;
    app.opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|e| format!("não foi possível abrir o navegador: {e}"))
}

#[tauri::command]
pub async fn print_selection(
    app: AppHandle,
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<(), String> {
    let img = capture::compose(&app, &window, &request)?;
    // The overlays sit above everything, the print dialog included.
    capture::close_all(&app);
    let png = capture::encode_png(&img, image::codecs::png::CompressionType::Fast)?;
    *app.state::<PrintState>().0.lock().unwrap() = Some(png);
    history::add(&app, img);

    if let Some(old) = app.get_webview_window(PRINT_LABEL) {
        let _ = old.destroy();
    }
    // Shown by print.ts once the image is loaded. Big enough for the print preview
    // that WebView2 draws inside the window on Windows.
    WebviewWindowBuilder::new(&app, PRINT_LABEL, WebviewUrl::App("print.html".into()))
        .title("Imprimir captura")
        .inner_size(900.0, 680.0)
        .min_inner_size(480.0, 360.0)
        .center()
        .always_on_top(true)
        .visible(false)
        .focused(true)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Opens the system print dialog for the print window's page.
#[tauri::command]
pub fn print_page(window: WebviewWindow) -> Result<(), String> {
    if window.label() != PRINT_LABEL {
        return Err("janela inválida".into());
    }
    window.print().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn close_print(app: AppHandle) {
    if let Some(w) = app.get_webview_window(PRINT_LABEL) {
        let _ = w.destroy();
    }
    *app.state::<PrintState>().0.lock().unwrap() = None;
}

fn search_jpeg(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let (w, h) = img.dimensions();
    let longest = w.max(h);
    let rgb = if longest > SEARCH_MAX_SIDE {
        let k = SEARCH_MAX_SIDE as f64 / longest as f64;
        let (nw, nh) = (
            ((w as f64 * k).round() as u32).max(1),
            ((h as f64 * k).round() as u32).max(1),
        );
        DynamicImage::ImageRgba8(imageops::resize(
            img,
            nw,
            nh,
            imageops::FilterType::Triangle,
        ))
        .to_rgb8()
    } else {
        DynamicImage::ImageRgba8(img.clone()).to_rgb8()
    };
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 88)
        .encode_image(&rgb)
        .map_err(|e| e.to_string())?;
    Ok(jpeg)
}

/// A page that posts the image to Google Lens right away. Browsers don't let a page
/// fill a file field with text, but a `DataTransfer` can hand it a `File`.
fn lens_page(jpeg: &[u8]) -> String {
    let data = base64(jpeg);
    format!(
        r#"<!doctype html>
<html lang="pt-BR">
<head>
<meta charset="utf-8">
<meta name="referrer" content="no-referrer">
<title>Pesquisando com o Google…</title>
<style>
  body {{ font: 15px -apple-system, "Segoe UI", system-ui, sans-serif; display: grid;
         place-items: center; min-height: 90vh; color: #333; background: #fafafa; }}
  main {{ text-align: center; }}
  img {{ max-width: 320px; max-height: 220px; border-radius: 8px; box-shadow: 0 2px 10px #0002; }}
  button {{ font: inherit; margin-top: 16px; padding: 8px 18px; border-radius: 8px;
           border: 0; background: #1a73e8; color: #fff; cursor: pointer; }}
  @media (prefers-color-scheme: dark) {{ body {{ background: #1e1e1e; color: #ddd; }} }}
</style>
</head>
<body>
<main>
  <img id="preview" alt="Captura do Kadro" src="data:image/jpeg;base64,{data}">
  <p>Abrindo o Google Lens…</p>
  <form id="lens" method="post" enctype="multipart/form-data">
    <input type="file" name="encoded_image" hidden>
    <button type="submit">Pesquisar com o Google</button>
  </form>
</main>
<script>
  const form = document.getElementById("lens");
  const params = new URLSearchParams({{ ep: "ccm", re: "dcsp", s: "4", st: String(Date.now()),
    hl: navigator.language || "pt-BR" }});
  form.action = "{LENS_UPLOAD}?" + params;
  try {{
    const b64 = document.getElementById("preview").src.split(",")[1];
    const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
    const file = new File([bytes], "kadro.jpg", {{ type: "image/jpeg" }});
    const dt = new DataTransfer();
    dt.items.add(file);
    form.elements.encoded_image.files = dt.files;
    form.submit();
  }} catch (e) {{
    document.querySelector("p").textContent =
      "Não foi possível enviar sozinho. Arraste a imagem para images.google.com.";
    form.hidden = true;
  }}
</script>
</body>
</html>
"#
    )
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
    }
}
