// Builds <out>/index.html from the shots screens.spec.ts wrote: each scene
// with the first two builds side by side, a diff image and the share of
// pixels that changed, most-changed first.
//
//   node visual/report.mjs <out>
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { chromium } from '@playwright/test';

const out = path.resolve(process.argv[2] ?? 'visual-out');
const scenes = [];
for (const project of readdirSync(out, { withFileTypes: true })) {
  if (!project.isDirectory()) continue;
  const dir = path.join(out, project.name);
  for (const f of readdirSync(dir).filter(
    (f) => f.endsWith('.json') && !f.endsWith('.styles.json')
  )) {
    scenes.push(JSON.parse(readFileSync(path.join(dir, f), 'utf8')));
  }
}

const browser = await chromium.launch();
const page = await browser.newPage();
const dataUrl = (file) =>
  'data:image/png;base64,' + readFileSync(file).toString('base64');

for (const scene of scenes) {
  const [a, b] = scene.builds;
  const file = (build) =>
    path.join(out, scene.project, `${scene.name}.${build}.png`);
  scene.files = scene.builds.map((build) => path.relative(out, file(build)));
  if (!b) continue;
  const result = await page.evaluate(
    async ([srcA, srcB]) => {
      const load = (src) =>
        new Promise((resolve) => {
          const img = new Image();
          img.onload = () => resolve(img);
          img.src = src;
        });
      const [ia, ib] = await Promise.all([load(srcA), load(srcB)]);
      const w = Math.max(ia.width, ib.width);
      const h = Math.max(ia.height, ib.height);
      const pixels = (img) => {
        const c = new OffscreenCanvas(w, h);
        const ctx = c.getContext('2d');
        ctx.drawImage(img, 0, 0);
        return ctx.getImageData(0, 0, w, h).data;
      };
      const pa = pixels(ia);
      const pb = pixels(ib);
      const c = new OffscreenCanvas(w, h);
      const ctx = c.getContext('2d');
      const d = ctx.createImageData(w, h);
      let changed = 0;
      for (let i = 0; i < pa.length; i += 4) {
        const delta = Math.max(
          Math.abs(pa[i] - pb[i]),
          Math.abs(pa[i + 1] - pb[i + 1]),
          Math.abs(pa[i + 2] - pb[i + 2])
        );
        const grey = (pa[i] + pa[i + 1] + pa[i + 2]) / 3;
        if (delta > 0) {
          changed++;
          d.data.set([255, 0, 0, 255], i);
        } else {
          d.data.set([grey, grey, grey, 60], i);
        }
      }
      ctx.putImageData(d, 0, 0);
      const blob = await c.convertToBlob({ type: 'image/png' });
      const buf = new Uint8Array(await blob.arrayBuffer());
      let bin = '';
      for (const x of buf) bin += String.fromCharCode(x);
      return { changed, total: w * h, png: btoa(bin) };
    },
    [dataUrl(file(a)), dataUrl(file(b))]
  );
  const diff = path.join(scene.project, `${scene.name}.diff.png`);
  writeFileSync(path.join(out, diff), Buffer.from(result.png, 'base64'));
  scene.diff = diff;
  scene.changed = result.changed;
  scene.share = result.changed / result.total;
}
await browser.close();

scenes.sort(
  (x, y) =>
    (y.share ?? 0) - (x.share ?? 0) ||
    `${x.project}/${x.name}`.localeCompare(`${y.project}/${y.name}`)
);
const esc = (s) => s.replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);
const rows = scenes
  .map((s) => {
    const pct = s.share === undefined ? '' : (s.share * 100).toFixed(3) + '%';
    const imgs = s.files
      .map(
        (f, i) =>
          `<figure><figcaption>${esc(s.builds[i])}</figcaption><a href="${f}"><img src="${f}" loading="lazy"></a></figure>`
      )
      .join('');
    const flip = s.files[1]
      ? `<figure class="flip"><figcaption>${esc(s.builds[0])} ⇄ ${esc(s.builds[1])} (hover)</figcaption><div><img src="${s.files[0]}" loading="lazy"><img class="top" src="${s.files[1]}" loading="lazy"></div></figure>`
      : '';
    const diff = s.diff
      ? `<figure><figcaption>diff</figcaption><a href="${s.diff}"><img src="${s.diff}" loading="lazy"></a></figure>`
      : '';
    return `<section id="${esc(s.project)}-${esc(s.name)}"><h2>${esc(s.project)} / ${esc(s.name)} <small>${s.changed === 0 ? 'identical' : pct + ' of pixels changed'}</small></h2><div class="row">${imgs}${flip}${diff}</div></section>`;
  })
  .join('\n');
const toc = scenes
  .map(
    (s) =>
      `<li><a href="#${esc(s.project)}-${esc(s.name)}">${esc(s.project)} / ${esc(s.name)}</a> ${s.changed === 0 ? '— identical' : s.share === undefined ? '' : '— ' + (s.share * 100).toFixed(3) + '%'}</li>`
  )
  .join('');
writeFileSync(
  path.join(out, 'index.html'),
  `<!doctype html><meta charset="utf-8"><title>Visual comparison</title>
<style>
body { font: 14px system-ui, sans-serif; margin: 1rem; }
.row { display: flex; gap: .5rem; align-items: flex-start; }
figure { margin: 0; flex: 1; min-width: 0; }
figure img { width: 100%; border: 1px solid #ccc; display: block; }
.flip div { position: relative; }
.flip .top { position: absolute; inset: 0; }
.flip div:hover .top { opacity: 0; }
small { color: #666; font-weight: normal; }
section { border-top: 1px solid #ddd; padding-top: .5rem; margin-top: 1rem; }
</style>
<h1>Visual comparison</h1>
<p>Most-changed first. The diff marks every pixel that differs in red. Hover the middle image to flip between builds.</p>
<ul>${toc}</ul>
${rows}
`
);
console.log(`${path.join(out, 'index.html')}: ${scenes.length} scenes`);
for (const s of scenes) {
  console.log(
    `${s.project}/${s.name}: ${s.changed === undefined ? '-' : s.changed + ' px (' + (s.share * 100).toFixed(3) + '%)'}`
  );
}
