// Embed the canonical scene registry verbatim so the design review also works offline.
import {readFile,writeFile} from "node:fs/promises";
const dir=new URL("../../docs/plans/mdshared-port-antigravity/",import.meta.url);
const path=new URL("usability-preview.html",dir);
const [base,preview]=await Promise.all([readFile(new URL("mockup-alt-b.html",dir),"utf8"),readFile(path,"utf8")]);
const start="<!-- BEGIN ALTERNATIVE B -->",end="<!-- END ALTERNATIVE B -->";
const i=preview.indexOf(start),j=preview.indexOf(end);
if(i<0||j<i||!base.includes("SCENES.push(...SCENE_LIST)"))throw Error("Missing scene registry or embed markers");
const result=preview.slice(0,i+start.length)+"\n"+base.trimEnd().replace(/[ \t]+$/gm,"").replaceAll("</script>","<\\/script>")+"\n"+preview.slice(j);
await writeFile(path,result.replaceAll("\r\n","\n"));
