// Renders scripts/pictures.html into PNG files: node scripts/pictures.mjs OUT
// Use scripts/pictures.sh, which installs playwright-core and converts them.
import { readFileSync, existsSync } from "node:fs";
import { chromium } from "playwright-core";

const out = process.argv[2];
const root = new URL("../", import.meta.url);
const read = (path) => readFileSync(new URL(path, root));
const version = /^version = "(.+)"$/m.exec(read("website/data/screenshots.toml"))[1];
const partial = (name) => read(`website/templates/partials/${name}.html`).toString().replace(/\{#[^]*?#\}/g, "");
const html = read("scripts/pictures.html").toString()
  .replaceAll("VERSION", version)
  .replace("<!-- partials/hills.html -->", partial("hills"))
  .replace("<!-- partials/boards.html -->", partial("boards"));

const types = { css: "text/css", svg: "image/svg+xml", webp: "image/webp", woff2: "font/woff2" };
const browser = await chromium.launch(process.env.CHROME ? { executablePath: process.env.CHROME } : {});
for (const [file, use, width, height, colorScheme, scale] of [
  ["header", "readme", 1280, 600, "light", 2],
  ["header-dark", "readme", 1280, 600, "dark", 2],
  ["og", "preview", 1200, 630, "light", 1],
]) {
  const page = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: scale, colorScheme });
  // Everything comes from website/static; nothing goes over the network.
  await page.route("**/*", (route) => {
    const { pathname } = new URL(route.request().url());
    if (pathname === "/") return route.fulfill({ contentType: "text/html", body: html.replace("<body>", `<body class="${use}">`) });
    if (!existsSync(new URL(`website/static${pathname}`, root))) return route.fulfill({ status: 404 });
    return route.fulfill({ contentType: types[pathname.split(".").pop()], body: read(`website/static${pathname}`) });
  });
  await page.goto("http://pictures.invalid/");
  await page.evaluate(async () => {
    await document.fonts.ready;
    await Promise.all([...document.images].map((image) => image.decode()));
  });
  await page.screenshot({ path: `${out}/${file}.png`, omitBackground: true });
  await page.close();
}
await browser.close();
