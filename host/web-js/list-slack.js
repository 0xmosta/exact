// Safe underflow slack (`align-content="end" | "flex-end"`) for vertical
// virtualized lists, kept outside SizeIndex so scroll extent, anchoring,
// end-follow and edge detection stay loop-free.
const SLACK_CSS = "flex-shrink:0;width:100%;pointer-events:none";
const fmt = n => Math.abs(n) < 1e-9 ? "0" : Number(n.toFixed(6)).toString();

export function underflowSlack(c) {
  if (!c.alignEnd || c.axis !== "y" || !c.geometry || (c.index.len === 0 && !c.fixed)) return 0;
  const slack = c.geometry.port_main - c.geometry.padding[0] - c.geometry.padding[1] - c.index.total;
  return slack > 0.01 ? slack : 0;
}

export function syncSlack(c) {
  const slack = underflowSlack(c);
  if (slack > 0) {
    let s = c.slackSpacer;
    if (!s) {
      const el = document.createElement("div");
      el.$exactTree = true;
      el.setAttribute("aria-hidden", "true");
      el.setAttribute("data-exact-list-slack", "");
      el.style.cssText = SLACK_CSS;
      c.slackSpacer = s = { el, size: null };
    }
    if (s.size === null || Math.abs(s.size - slack) > 0.01) {
      s.el.style.setProperty("height", fmt(slack) + "px");
      s.size = slack;
    }
    if (c.el.firstChild !== s.el) c.el.insertBefore(s.el, c.el.firstChild);
  } else if (c.slackSpacer) {
    c.slackSpacer.el.remove();
    c.slackSpacer = null;
  }
}
