// What a reader of "The way" may rely on, measured in the page itself.
// Evaluated as one expression by way.spec.ts; it returns plain data.
(() => {
  const all = (s) => [...document.querySelectorAll("#way " + s)];
  const words = { "at-computer": "computer", "at-emulator": "emulator", "at-practice": "practice board", "at-board": "real board" };
  // the colours as the key on the page explains them
  const key = {};
  for (const [c, word] of Object.entries(words)) {
    const k = document.querySelector(`#way .wy-key .full.${c}`);
    key[getComputedStyle(k).backgroundColor] = word;
  }
  const lines = all(".wy-each li");
  // each circle: the place its colour stands for, and whether the line in the
  // list below names that place, a date and a version
  const steps = all(".wy-steps > li:not(.later)").map((li, i) => {
    const dot = li.querySelector(".wy-dot");
    const place = key[getComputedStyle(dot).borderTopColor] || "";
    const line = lines[i].textContent;
    const at = place ? line.lastIndexOf(place) : -1;
    const proof = at < 0 ? "" : line.slice(at);
    return {
      no: li.querySelector(".wy-name b").textContent,
      place,
      ring: dot.classList.contains("passed") ? "passed" : dot.classList.contains("failing") ? "failing" : "",
      line,
      proven: /\d{1,2} [A-Z][a-z]{2} · [0-9a-f]{7,8}\b/.test(proof),
    };
  });
  // nothing the reader needs lies over something else
  const box = all(".wy-label, .wy-steps .wy-dot, .wy-flag, .wy-goal p, .wy-mid, .wy-now li, .wy-other, .wy-box, .wy-none-yet");
  const overlaps = [];
  for (let i = 0; i < box.length; i++) {
    for (let j = i + 1; j < box.length; j++) {
      const [a, b] = [box[i], box[j]];
      if (a.contains(b) || b.contains(a)) continue;
      const [p, q] = [a.getBoundingClientRect(), b.getBoundingClientRect()];
      if (!p.width || !q.width) continue;
      if (p.left < q.right - 1 && q.left < p.right - 1 && p.top < q.bottom - 1 && q.top < p.bottom - 1) {
        overlaps.push(`${a.textContent.trim().slice(0, 30)} x ${b.textContent.trim().slice(0, 30)}`);
      }
    }
  }
  return {
    colours: Object.keys(key).length,
    steps,
    overlaps,
    wide: document.documentElement.scrollWidth - innerWidth,
    // text cut off at the right edge of the screen
    cut: all(".wy-name, .wy-short, .wy-h, .wy-now li, figcaption")
      .filter((e) => e.getBoundingClientRect().right > innerWidth + 1)
      .map((e) => e.textContent.slice(0, 30)),
    // text that runs out of the picture, or out of the goal's band
    out: (() => {
      const map = all(".wy-map")[0].getBoundingClientRect();
      const mid = all(".wy-mid")[0].getBoundingClientRect();
      const low = all(".wy-now li, .wy-other, .wy-label").filter((e) => e.getBoundingClientRect().bottom > map.bottom);
      const goal = all(".wy-goal").filter((e) => e.getBoundingClientRect().bottom > mid.top);
      return [...low, ...goal].map((e) => e.textContent.slice(0, 30));
    })(),
    moved: all(".wy-moved li").filter((l) => !l.hidden).length,
    pictures: all("img").map((i) => i.naturalWidth),
  };
})();
