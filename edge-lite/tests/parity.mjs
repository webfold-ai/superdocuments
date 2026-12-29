import assert from "node:assert/strict";
import fs from "node:fs";
import {spawnSync} from "node:child_process";
import {createHash} from "node:crypto";
import path from "node:path";
const build=process.env.EDGE_BUILD_DIR??path.resolve("../../build");
const bytes=fs.readFileSync(path.join(build,"superdocuments_edge.wasm"));
const module=new WebAssembly.Module(bytes);
assert.deepEqual(WebAssembly.Module.imports(module),[]);
const code={txt:1,md:2,csv:3,html:4,vtt:5,ics:6};
const utf8=s=>Buffer.from(s,"utf8");
const utf16=s=>Buffer.concat([Buffer.from([255,254]),Buffer.from(s,"utf16le")]);
const ics=lines=>lines.join("\r\n")+"\r\n";
const fixtures=[
 ["txt","utf8-rtl",utf8("مرحبا بالعالم\n日本語 café e\u0301 🦜\r\n"),"日本語"],
 ["txt","empty",Buffer.alloc(0),""],
 ["md","markdown-literal",utf8("# Heading\n\n- α\n- **bold**\n\n<script>raw text</script>\n"),"**bold**"],
 ["md","bom",Buffer.concat([Buffer.from([239,187,191]),utf8("# Māori\n")]),"Māori"],
 ["csv","quotes-comma",utf8('city,value\n"Hobart, TAS",4\n"Launceston ""north""",8\n'),"Hobart, TAS"],
 ["csv","quoted-multiline",utf8('name,note\r\nA,"first\r\nsecond | café"\r\n'),"first<br>second \\| café"],
 ["csv","semicolon",utf8('name;count\n"雪";42\n'),"雪"],
 ["csv","tab",utf8('name\tvalue\n"é"\t"3"\n'),"é"],
 ["csv","utf16",utf16("city,value\r\n東京,9\r\n"),"東京"],
 ["csv","bom-utf8",Buffer.concat([Buffer.from([239,187,191]),utf8("a,b\n1,2\n")]),"| a | b |"],
 ["csv","ragged-small",utf8("a,b,c\n1,2\n3\n"),"| 3 |"],
 ["csv","empty",Buffer.alloc(0),""],
 ["html","entities",utf8('<html lang="ja"><body><h1>資料 &amp; facts</h1><p>Fran&ccedil;ais &nbsp; &#x03b1; &#x1F984;</p></body></html>'),"資料 & facts"],
 ["html","table",utf8('<table><caption>Amounts</caption><tr><th>Name</th><th>Value</th></tr><tr><td>Hobart</td><td>24</td></tr><tr><td>Launceston</td><td>8</td></tr></table>'),"Launceston"],
 ["html","multilingual-list",utf8('<html lang="ar"><h2>مرحبا</h2><ul><li>日本語</li><li><strong>é</strong></li></ul></html>'),"日本語"],
 ["html","link-no-fetch",utf8('<p>See <a href="https://example.invalid/no-fetch">reference</a>.</p>'),"example.invalid"],
 ["html","marked-math",utf8('<p>Equation:</p><math><mfrac><mi>x</mi><mn>2</mn></mfrac></math>'),"Equation"],
 ["vtt","cue-metadata",utf8("WEBVTT\n\nNOTE skip this\n\nID1\n00:01.000 --> 00:03.000 align:start\n日本語\nsecond line\n"),"日本語 second line"],
 ["vtt","crlf-bom",Buffer.concat([Buffer.from([239,187,191]),utf8("WEBVTT\r\n\r\n00:00:01.000 --> 00:00:02.000\r\nMāori\r\n")]),"Māori"],
 ["vtt","empty-track",utf8("WEBVTT\n"),""],
 ["ics","timezone-recurrence",utf8(ics(["BEGIN:VCALENDAR","VERSION:2.0","X-WR-CALNAME:Local Calendar","BEGIN:VEVENT","SUMMARY:Meeting\\, Tasmania","DTSTART;TZID=Australia/Hobart:20261227T090000","RRULE:FREQ=WEEKLY;COUNT=2","DESCRIPTION:First\\nSecond","END:VEVENT","END:VCALENDAR"])),"(Australia/Hobart)"],
 ["ics","folded-task",utf8(ics(["BEGIN:VCALENDAR","VERSION:2.0","BEGIN:VTODO","SUMMARY:Réunion","DESCRIPTION:Folded line"," continued","DUE:20261228","END:VTODO","END:VCALENDAR"])),"Folded linecontinued"],
 ["ics","alarm",utf8(ics(["BEGIN:VCALENDAR","BEGIN:VEVENT","SUMMARY:Reminder","BEGIN:VALARM","ACTION:DISPLAY","TRIGGER:-PT15M","END:VALARM","END:VEVENT","END:VCALENDAR"])),"-PT15M"],
];
function native(bin,fmt,input){const r=spawnSync(path.join(build,bin),[fmt],{input,maxBuffer:1024*1024,timeout:5000});return {status:r.status,out:r.stdout,err:r.stderr};}
function wasm(fmt,input,instance=new WebAssembly.Instance(module,{})){
 const x=instance.exports,p=x.input_reserve(input.length);
 if(p){new Uint8Array(x.memory.buffer,p,input.length).set(input);}
 const status=x.convert_document(code[fmt]??99);
 const len=x.output_len();assert(len<=262144);
 return {status,out:Buffer.from(new Uint8Array(x.memory.buffer,x.output_ptr(),len))};
}
const digest=b=>createHash("sha256").update(b).digest("hex");
let passes=0;
for(const [fmt,id,input,marker] of fixtures){
 const original=native("native-reference",fmt,input);
 const bounded=native("edge-native",fmt,input);
 const w=wasm(fmt,input);
 assert.equal(original.status,0,id);
 assert.equal(bounded.status,0,id);
 assert.equal(w.status,0,id);
 assert.deepEqual(w.out,original.out,id);
 assert.deepEqual(bounded.out,original.out,id);
 assert(w.out.toString("utf8").includes(marker),id+" marker missing: "+w.out.toString("utf8").slice(0,300));
 console.log(JSON.stringify({format:fmt,id,inputBytes:input.length,outputBytes:w.out.length,sha256:digest(w.out),pass:true}));
 passes++;
}
const negatives=[
 ["pdf",utf8("%PDF-"),1],
 ["txt",Buffer.alloc(65537,65),2],
 ["txt",Buffer.from([255]),3],
 ["txt",Buffer.from([65,0,66]),3],
 ["csv",utf8('a,b\n"unfinished'),3],
 ["csv",utf8('a,b\nx"y",z\n'),3],
 ["csv",utf8('a,b;c\n1,2;3\n'),3],
 ["csv",Buffer.from([255,254,65]),3],
 ["csv",utf8(Array(200).fill("x").join("\n")+"\n"+Array(200).fill("a").join(",")+"\n"),4],
 ["csv",utf8('"'+ "\n".repeat(65534)+'"'),4],
 ["html",utf8("<div>".repeat(129)+"x"),2],
 ["vtt",utf8("WEBVTT\n\nwrong --> 00:02.000\ntext\n"),3],
 ["vtt",utf8("WEBVTTwrong\n"),3],
 ["ics",utf8(ics(["BEGIN:VCALENDAR","BEGIN:VEVENT","END:VTODO","END:VCALENDAR"])),3],
 ["ics",utf8(ics(["BEGIN:VCALENDAR","END:VCALENDAR","BEGIN:VCALENDAR","END:VCALENDAR"])),3],
];
for(const [fmt,input,expected] of negatives){
 const n=native("edge-native",fmt,input),w=wasm(fmt,input);
 assert.equal(n.status,expected,fmt+" native negative");assert.equal(w.status,expected,fmt+" wasm negative");
 assert.equal(n.out.length,0);assert.equal(w.out.length,0);
}
const instance=new WebAssembly.Instance(module,{});
assert.equal(wasm("txt",utf8("private synthetic marker"),instance).status,0);
assert.equal(wasm("unsupported",utf8("bad"),instance).out.length,0);
assert.equal(wasm("txt",Buffer.alloc(65537),instance).out.length,0);
assert.throws(()=>instance.exports.memory.grow(1024),RangeError);
console.log(`parity ${passes}/${fixtures.length}; refusal ${negatives.length}/${negatives.length}; stale buffers+64MiB memory cap PASS; wasm ${bytes.length} bytes; imports=0`);
