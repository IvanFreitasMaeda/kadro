// Print window: shows the capture as it will go on paper, with "Salvar como PDF…" and
// "Imprimir…". The system print dialog opens only on request: on macOS it is a sheet
// over this window and would hide the PDF button. The Rust side does the printing
// (window.print() isn't wired on macOS).
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

const img = document.getElementById("img") as HTMLImageElement;

const close = () => invoke("close_print");
const print = () => invoke("print_page").catch((err) => console.error(err));

document.getElementById("close")!.addEventListener("click", () => void close());
const pdfBtn = document.getElementById("pdf")!;
if (navigator.userAgent.includes("Mac")) {
  document.querySelectorAll<HTMLElement>("[title]").forEach((b) => (b.title = b.title.replace(/Ctrl\+/g, "⌘")));
}
pdfBtn.addEventListener("click", async () => {
  try {
    if (await invoke<boolean>("save_print_pdf")) void close();
  } catch (err) {
    console.error(err);
  }
});
document.getElementById("print")!.addEventListener("click", () => void print());
document.addEventListener("keydown", (e) => {
  const mod = e.metaKey || e.ctrlKey;
  const key = e.key.toLowerCase();
  if (e.key === "Escape") void close();
  else if (e.key === "Enter" || (mod && key === "p")) {
    e.preventDefault();
    void print();
  } else if (mod && key === "s") {
    e.preventDefault();
    pdfBtn.click();
  }
});
// Windows and Linux tell the page when the dialog closes: the job is spooled by then.
window.addEventListener("afterprint", () => void close());

async function init() {
  img.src = convertFileSrc(`p/${Date.now()}`, "kadro");
  await img.decode();
  const win = getCurrentWindow();
  await win.show();
  await win.setFocus();
}

init().catch((err) => {
  console.error(err);
  void close();
});
