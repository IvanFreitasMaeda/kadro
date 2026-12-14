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
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::{capture, config, history};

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

/// "Salvar como PDF…" in the print window. The macOS print panel opened for the
/// webview has no PDF menu, so Kadro writes the PDF itself, on every system.
#[tauri::command]
pub async fn save_print_pdf(app: AppHandle, window: WebviewWindow) -> Result<bool, String> {
    let png = serve_print(&app).ok_or("nada para salvar")?;
    let img = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?
        .to_rgb8();
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 92)
        .encode_image(&img)
        .map_err(|e| e.to_string())?;
    let pdf = pdf_page(&jpeg, img.width(), img.height());

    let dir = config::save_dir(&app).unwrap_or_else(|_| config::default_save_dir());
    let chosen = app
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Salvar como PDF")
        .set_directory(dir)
        .set_file_name(capture::file_name_ext(chrono::Local::now(), "pdf"))
        .add_filter("Documento PDF", &["pdf"])
        .blocking_save_file();
    let Some(path) = chosen.and_then(|p| p.as_path().map(std::path::Path::to_path_buf)) else {
        return Ok(false);
    };
    let path = if path.extension().is_none() {
        path.with_extension("pdf")
    } else {
        path
    };
    std::fs::write(&path, pdf).map_err(|e| format!("não foi possível salvar: {e}"))?;
    Ok(true)
}

#[tauri::command]
pub fn close_print(app: AppHandle) {
    if let Some(w) = app.get_webview_window(PRINT_LABEL) {
        let _ = w.destroy();
    }
    *app.state::<PrintState>().0.lock().unwrap() = None;
}

/// A one-page A4 PDF (portrait or landscape, like the image) with the JPEG at the top,
/// fitted inside 12 mm margins and never larger than 96 dpi, as in the print preview.
fn pdf_page(jpeg: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (pw, ph) = if w > h {
        (841.89, 595.28)
    } else {
        (595.28, 841.89)
    };
    let margin = 34.0;
    let k = ((pw - 2.0 * margin) / w as f64)
        .min((ph - 2.0 * margin) / h as f64)
        .min(0.75);
    let (iw, ih) = (w as f64 * k, h as f64 * k);
    let (x, y) = ((pw - iw) / 2.0, ph - margin - ih);
    let content = format!("q {iw:.2} 0 0 {ih:.2} {x:.2} {y:.2} cm /Im0 Do Q");

    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    let mut obj = |out: &mut Vec<u8>, head: String, stream: Option<&[u8]>| {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{head}\n", offsets.len()).as_bytes());
        if let Some(data) = stream {
            out.extend_from_slice(b"stream\n");
            out.extend_from_slice(data);
            out.extend_from_slice(b"\nendstream\n");
        }
        out.extend_from_slice(b"endobj\n");
    };
    obj(&mut out, "<< /Type /Catalog /Pages 2 0 R >>".into(), None);
    obj(
        &mut out,
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        None,
    );
    obj(
        &mut out,
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw} {ph}] \
             /Resources << /XObject << /Im0 5 0 R >> >> /Contents 4 0 R >>"
        ),
        None,
    );
    obj(
        &mut out,
        format!("<< /Length {} >>", content.len()),
        Some(content.as_bytes()),
    );
    obj(
        &mut out,
        format!(
            "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB \
             /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>",
            jpeg.len()
        ),
        Some(jpeg),
    );
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes(),
    );
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            offsets.len() + 1
        )
        .as_bytes(),
    );
    out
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
    fn pdf_has_valid_xref() {
        let pdf = super::pdf_page(b"JPEGDATA", 800, 600);
        assert!(pdf.starts_with(b"%PDF-1.4"));
        let tail = pdf.len() - 64;
        let text = String::from_utf8_lossy(&pdf[tail..]);
        let start: usize = text
            .split("startxref\n")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let xref = std::str::from_utf8(&pdf[start..]).unwrap();
        assert!(xref.starts_with("xref\n0 6\n"));
        // Every xref entry points at "N 0 obj".
        for (i, line) in xref.lines().skip(3).take(5).enumerate() {
            let off: usize = line[..10].parse().unwrap();
            assert!(pdf[off..].starts_with(format!("{} 0 obj", i + 1).as_bytes()));
        }
        let page = String::from_utf8_lossy(&pdf);
        assert!(page.contains("/MediaBox [0 0 841.89 595.28]"));
    }

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
    }
}
