// Print window: shows the capture as it will go on paper and opens the system print
// dialog. The Rust side does the printing (window.print() isn't wired on macOS).
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

const img = document.getElementById("img") as HTMLImageElement;

const close = () => invoke("close_print");
const print = () => invoke("print_page").catch((err) => console.error(err));

document.getElementById("close")!.addEventListener("click", () => void close());
document.getElementById("pdf")!.addEventListener("click", async () => {
  try {
    if (await invoke<boolean>("save_print_pdf")) void close();
  } catch (err) {
    console.error(err);
  }
});
document.getElementById("print")!.addEventListener("click", () => void print());
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") void close();
  else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "p") {
    e.preventDefault();
    void print();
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
  // Let the window draw before the dialog (a sheet on macOS) opens over it.
  requestAnimationFrame(() => setTimeout(() => void print(), 150));
}

init().catch((err) => {
  console.error(err);
  void close();
});
