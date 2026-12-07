(()=>{
// The rendered href belongs to the build's address until the browser supplies its own.
// Keep native link actions working while the parser or runtime is still pending.
const holdLinks = () => {
  const selector = "a[data-exact-href]";
  const controller = new AbortController();
  const { signal } = controller;
  let lastAddress;
  const refresh = link => {
    if (!(link instanceof HTMLAnchorElement)) return;
    const authored = link.dataset.exactHref;
    if (!/^[\0- ]*[#?]/.test(authored)) return;
    // Keep an empty query delimiter and make a double-slash path safe to write as an href.
    const href = location.pathname[0] === "/" && location.origin !== "null"
      ? new URL(authored, location.href).href.replace(/^[^/]+\/\/[^/]*/, "").replace(/^\/\//, "/.//")
      : authored;
    if (link.getAttribute("href") !== href) link.setAttribute("href", href);
  };
  const scan = () => {
    lastAddress = location.href.split("#", 1)[0];
    document.querySelectorAll(selector).forEach(refresh);
  };
  const addressChanged = () => {
    if (location.href.split("#", 1)[0] !== lastAddress) scan();
  };
  const action = event => refresh(event.composedPath().find(node => node instanceof HTMLAnchorElement));
  for (const kind of ["click", "pointerover", "pointerdown", "auxclick", "contextmenu", "dragstart", "focusin"]) {
    addEventListener(kind, action, { capture: true, signal });
  }
  if (document.readyState === "loading") {
    document.addEventListener("readystatechange", scan, { once: true, signal });
  } else {
    scan();
  }
  addEventListener("popstate", addressChanged, { capture: true, signal });
  if (self.navigation?.currentEntry) self.navigation.addEventListener("currententrychange", addressChanged, { signal });
  else for (const method of ["pushState", "replaceState"]) {
    const owner = Object.hasOwn(history, method) ? history : Object.getPrototypeOf(history);
    const descriptor = Object.getOwnPropertyDescriptor(owner, method);
    if (!descriptor?.writable || typeof descriptor.value !== "function") continue;
    const original = descriptor.value;
    const wrapped = function (...args) {
      const result = original.apply(this, args);
      if (!signal.aborted && this === history) addressChanged();
      return result;
    };
    Object.defineProperty(owner, method, { ...descriptor, value: wrapped });
    signal.addEventListener("abort", () => {
      const current = Object.getOwnPropertyDescriptor(owner, method);
      if (current?.writable && current.value === wrapped) Object.defineProperty(owner, method, descriptor);
    }, { once: true });
  }
  return {
    paint() {
      if (!signal.aborted && document.readyState === "loading") scan();
    },
    release() {
      controller.abort();
    },
  };
};
const links = holdLinks();
let d=document,q=[],u=[],K=["click","keydown","input","change"],P=["pointerover","pointerdown","pointermove"],r=removeEventListener,x=self.exact??={},c=()=>d.querySelector('script[type="application/vnd.exact.checkpoint"]'),g=()=>c()&&!x.ready&&(c().dataset.src&&(x.answers=fetch(c().dataset.src).then(r=>r.ok?r.text():null).catch(()=>null)),x.ready=import(new URL(c().dataset.entry,d.baseURI).href).catch(e=>{x.ready=x.answers=void 0;u.length=0;for(let i of q.splice(0))if(i.type!="click")q.push(i);throw e})),p=f=>d.readyState=="loading"?d.addEventListener("DOMContentLoaded",f,{once:!0}):f(),i=f=>(self.requestIdleCallback??setTimeout)(f),w=()=>JSON.parse(c().dataset.wake||"[]").some(([q,m])=>(q=matchMedia(q)).matches!=m||q.addEventListener("change",g,{once:!0})),y=()=>{let n=d.querySelectorAll("[data-exact-on~=intersect]");if(n.length){let o=new IntersectionObserver(e=>e.some(e=>e.isIntersecting)&&g());n.forEach(e=>o.observe(e));addEventListener("scroll",g,{once:!0,capture:!0})}},s=()=>{try{return Object.keys(localStorage).some(k=>k.startsWith("exact.secret."))}catch{}},v=()=>p(()=>{let e=c()?.dataset;if(e)e.path!="/"+location.pathname.split("/").filter(e=>e).join("/").replace(/["<>^`{}|]/g,c=>"%"+c.charCodeAt().toString(16).toUpperCase())?g():e.activate=="idle"?d.readyState=="complete"?i(g):addEventListener("load",()=>i(g),{once:!0}):e.activate=="interaction"&&!q.length&&!u.length&&!w()&&!s()&&!y()||g()}),t=e=>{let E=e.target,n=e.type=="input"||e.type=="change",k=e.type=="click",s=k||n?E?.closest?.(n?"[data-exact-on]":"[data-exact-on~=press]"):E?.matches?.("[data-exact-on~=press]:not(button,a[href],input,select,textarea,summary)")?E:null;if(!s)return;if(n){e.type=="input"&&E.type!="checkbox"&&q.some(i=>i.target==E&&i.type=="input")||q.push({type:e.type,target:E,native:x.nativeTopics});return g()}let b=E.closest?.(":disabled,[disabled]:not([disabled='false'])");if(b&&(!k||s.contains(b)))return;!E.closest?.("a[href]")&&(k?!e.button:!e.repeat&&!e.defaultPrevented&&!e.isComposing&&e.keyCode!=229&&!e.metaKey&&!e.ctrlKey&&!e.altKey&&(e.key=="Enter"||e.key==" "&&s.getAttribute("role")!="link")&&!E.isContentEditable)&&(q.push({type:"click",target:s,event:e,sample:k?{detail:e.detail,pointerType:e.pointerType}:void 0,native:x.nativeTopics}),g())},z=e=>{if(e.pointerType)x.pt=e.pointerType};let o=e=>e.newState=="open"&&(e.target.matches?.("[popover][role=menu]")||e.target.querySelector?.(":scope>[data-alertpart=message]"))&&g(),h=e=>{if(e.defaultPrevented)return;let P=e.composedPath(),f=P[0],j=e.key?.toLowerCase();if(!c()&&d.readyState!="loading"||e.isComposing||e.keyCode==229||!e.metaKey&&!e.ctrlKey&&j!="escape"&&(f.isContentEditable||f.localName=="textarea"||f.localName=="input"&&!/^(ch|ra|bu|su|re|fi|im|co|hi)/.test(f.type)))return;let m=["Meta","Control","Alt","Shift"].filter(m=>e.getModifierState?.(m)),b=e.key=="Dead"||/[^\0-\x7f]/.test(e.key)||e.shiftKey&&/^Digit/.test(e.code),n=0;for(let a of d.querySelectorAll("button[aria-keyshortcuts]"))for(let s of a.getAttribute("aria-keyshortcuts").split(/\s+/)){let p=s=="+"?["Plus"]:s.replace(/\+\+$/,"+Plus").split("+"),k=p.pop();k=k=="Plus"?"+":k=="Space"?" ":k;if(k&&p.every(k=>m.includes(k))&&m.every(k=>p.includes(k)))n|=(k.length==1?k.toLowerCase()==j:k==e.key)?1+!!a.checkVisibility?.({visibilityProperty:!0}):b}if(n){if(n>1&&(e.metaKey||!(e.ctrlKey&&e.altKey)&&(e.ctrlKey||e.altKey||!/^(Enter| |Escape|Arrow|Home|End|Page)/.test(e.key))))e.preventDefault();if(q.at(-1)?.event==e){if(!e.defaultPrevented)return;q.pop()}e.repeat||u.push([e,P]);g()}};for(let k of K)addEventListener(k,e=>x.nativeReplay===!0&&(x.nativeReplay=e),!0),addEventListener(k,t,!0);for(let k of P)addEventListener(k,z,{capture:!0,passive:!0});d.addEventListener("keydown",h,!0);addEventListener("beforetoggle",o,!0);x.q=q;x.taps=()=>{links.release();for(let k of K)r(k,t,!0);for(let k of P)r(k,z,!0);r("beforetoggle",o,!0);d.removeEventListener("keydown",h,!0);return q};x.keys=()=>u.splice(0);let A=d.head.querySelector("meta[name=exact-agent]")&&["","1"].includes(new URLSearchParams(location.search).get("agent")),n=()=>{let e=d.head.querySelector("meta[name=exact-native]"),t=new Set;e&&!x.nativeAttempt&&(x.nativeLoad=import(new URL(e.content,d.baseURI).href).then(m=>{x.nativeArtifact||(m.connect?.({agent:!1,now:()=>x.clock?.now??performance.now(),changed:c=>x.nativeChanged?x.nativeChanged(c):t.add(c+""),replayed:e=>e?x.nativeReplay===e:!!x.nativeReplay}),x.nativeTopics=t,x.nativeArtifact=Promise.resolve(m))}).catch(()=>x.nativeAttempt||=1))},m=()=>A||i(n),R=requestAnimationFrame,B=0,b=()=>B++||(links.paint(),v(),m());try{if(!PerformanceObserver.supportedEntryTypes.includes("paint"))throw 0;new PerformanceObserver((l,o)=>{o.disconnect();b()}).observe({type:"paint",buffered:!0});addEventListener("load",()=>B||R(()=>R(()=>setTimeout(b,250))),{once:!0})}catch{v();R(m)}A&&p(g)})()
