// Run after capture-reference.mjs. Check navigation, not visual equivalence.
import assert from "node:assert/strict";
import {createRequire} from "node:module";
import {readFile} from "node:fs/promises";
const root=new URL("../../",import.meta.url);
const {chromium}=createRequire(new URL("webui/package.json",root))("playwright");
const {states,scenes}=JSON.parse(await readFile(new URL("artifacts/desktop-parity/reference/manifest.json",root)));
const url=new URL("docs/plans/mdshared-port-antigravity/usability-preview.html",root);
const browser=await chromium.launch();
try{
  const p=await browser.newPage({viewport:{width:1366,height:768},reducedMotion:"reduce"});
  const errors=[];
  p.on("pageerror",e=>errors.push(e.message));
  p.on("request",r=>{if(!/^(file:|about:)/.test(r.url()))errors.push(r.url())});
  p.setDefaultTimeout(3000);
  await p.goto(url.href);
  assert.deepEqual(await p.locator("#screens optgroup option").evaluateAll(opts=>opts.map(o=>o.value)),scenes.map(s=>s.id));
  const frame=await p.locator("#stageB").elementHandle().then(el=>el.contentFrame());
  for(const {id,scene,selection} of states){
    await p.selectOption("#screens",scene);
    if(scene==="torbox-full"){
      for(const [kind,value] of [["tab",["Torrents","Web","Usenet"].indexOf(selection.tbTab)],["filter",["all","cached","onlist"].indexOf(selection.tbFilter)]]){
        const control=p.locator(`[data-tb=${kind}][data-tbv="${value}"]`);
        await control.click();
        assert.equal(await control.getAttribute(kind==="tab"?"aria-selected":"aria-pressed"),"true",id);
      }
      assert(await p.isVisible("#workspace #ibTbx")&&await p.isVisible("#toolbar")&&await p.isVisible("nav"),id);
    }else if(scene==="torbox-hosters"){
      assert(await p.isVisible("#tb-hostList"),id);
      await p.click("#tb-foot [data-tb=close]");
    }else{
      assert(await p.isVisible("#stageB"),id);
      await frame.evaluate(({scene,selection})=>{
        for(const [key,value] of Object.entries(selection)){
          const item=[...document.querySelectorAll("#stage [onclick]")].find(el=>el.getAttribute("onclick").startsWith(`STATE.${key}='${value}'`));
          if(!item?.getClientRects().length)throw Error(`Hidden or missing ${scene}: ${key} ${value}`);
          item.click();
        }
        if(STATE.scene!==scene||!document.querySelector("#stage").innerText.trim()||
           Object.entries(selection).some(([k,v])=>STATE[k]!==v))throw Error(`Wrong state: ${scene}`);
        if(scene==="servers-switch"&&!document.querySelector(".menu-pop")?.getClientRects().length)throw Error("Server menu hidden");
      },{scene,selection});
    }
  }
  console.log(`${scenes.length} original screens, ${states.length} states opened`);
  await p.setViewportSize({width:1024,height:640});
  await p.click("#myBox");
  await p.click('[data-tb=tab][data-tbv="1"]');
  await p.click("nav [data-value=sites-home]");
  await frame.locator(".main-pane tbody tr").nth(2).click();
  assert.match(await frame.locator(".pane-card").last().locator(".crumbs").innerText(),/notes/);
  await p.click("#toolbar [data-act=options]");
  await frame.locator(".modal-ftr button",{hasText:"Cancel"}).click();
  assert.equal(await p.inputValue("#screens"),"sites-twopane");
  await p.click("nav [data-value=sites-transfers]");
  assert(await frame.isVisible(".xfer-body"));
  await p.click("#myBox");
  assert.match(await p.innerText("#tb-count"),/6 of 6/);
  await p.click("nav [data-value=All]");
  await p.click("#add");
  await p.click("[data-act=batch]");
  await p.click("[data-act=cachedOnly]");
  assert.match(await p.innerText("#addNote"),/1 via TorBox · 3 direct/);
  assert.deepEqual(errors,[]);
  console.log("TorBox → WebDAV → Options → Transfers → TorBox → Downloads → Smart Add OK; no page errors or external requests.");
}finally{await browser.close()}
