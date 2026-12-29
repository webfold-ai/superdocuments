import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {copyFile,mkdtemp,rm} from 'node:fs/promises';
import {resolve,dirname} from 'node:path';
import {tmpdir} from 'node:os';
import {fileURLToPath} from 'node:url';
import {createHash} from 'node:crypto';
const {Miniflare,convertV4MiniflareOptions}=await import(process.env.MINIFLARE_MODULE||'miniflare');
const here=dirname(fileURLToPath(import.meta.url)),out=resolve(process.env.EDGE_BUILD_DIR??'out'),root=await mkdtemp(resolve(tmpdir(),'superdocuments-selfhost-workerd-'));
for(const f of ['worker.mjs','api.mjs'])await copyFile(resolve(here,'../worker',f),resolve(root,f));
await copyFile(resolve(out,'superdocuments_edge.wasm'),resolve(root,'superdocuments_edge.wasm'));
const wasmBytes=readFileSync(resolve(root,'superdocuments_edge.wasm')),module=new WebAssembly.Module(wasmBytes),key='fixture-only-0123456789abcdef0123456789abcdef';
const mf=new Miniflare({...convertV4MiniflareOptions({host:'127.0.0.1',port:0,telemetry:{enabled:false},cf:false,workers:[{name:'superdocuments-selfhost',compatibilityDate:'2026-12-01',modulesRoot:root,modules:[...['worker.mjs','api.mjs'].map(f=>({path:resolve(root,f),type:'ESModule'})),{path:resolve(root,'superdocuments_edge.wasm'),type:'CompiledWasm'}],bindings:{SUPERDOCUMENTS_API_ENABLED:'true',SUPERDOCUMENTS_API_KEY:key}}]})});
const url='http://localhost/v1/convert',codes={txt:1,md:2,csv:3,html:4,vtt:5,ics:6},hash=x=>createHash('sha256').update(x).digest('hex');
const raw=(format,data,headers={},target=url)=>mf.dispatchFetch(target,{method:'POST',headers:{'content-type':'application/octet-stream','x-document-format':format,'x-api-key':key,...headers},body:data});
let passed=0,parity=0;
const check=async(p,status)=>{const r=await p;assert.equal(r.status,status,await r.clone().text());passed++;return r};
try{
await check(raw('txt','x',{'x-api-key':''}),401);
await check(raw('txt','x',{'x-api-key':'wrong-0123456789abcdef0123456789abcdef'}),401);
await check(raw('txt','x',{authorization:'Bearer not-a-session'}),401);
await check(raw('txt','x',{cookie:'session=not-forwarded'}),401);
await check(raw('txt','x',{},url+'?url=https://example.invalid'),404);
await check(mf.dispatchFetch('http://localhost/'),404);
await check(mf.dispatchFetch(url),405);
await check(raw('txt','x',{'content-encoding':'gzip'}),415);
await check(raw('txt','x',{'content-type':'text/plain'}),415);
await check(raw('docx','x'),400);await check(raw('pdf','x'),400);
await check(raw('txt',''),400);await check(raw('txt',new Uint8Array(65537)),413);
await check(raw('csv','a,b\n"unfinished'),400);
await check(raw('txt',new Uint8Array([255])),400);
await check(mf.dispatchFetch('http://localhost/healthz'),200);
for(const [format,text] of [
 ['txt','Pure text Café 🦅'],['md','# Markdown\n\nText'],['csv','city,count\nHobart,2\nLaunceston,3\n'],
 ['html','<h1>Title</h1><p>Native</p>'],['vtt','WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nCaption\n'],
 ['ics','BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nSUMMARY:Meeting\r\nDTSTART:20261227T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n']]){
 const r=await check(raw(format,text),200),bytes=Buffer.from(await r.arrayBuffer());
 const x=(await WebAssembly.instantiate(module,{})).exports,b=Buffer.from(text),p=x.input_reserve(b.length);
 new Uint8Array(x.memory.buffer,p,b.length).set(b);assert.equal(x.convert_document(codes[format]),0);
 assert.deepEqual(bytes,Buffer.from(new Uint8Array(x.memory.buffer,x.output_ptr(),x.output_len())));
 assert.equal(r.headers.get('x-superdocuments-output-sha256'),hash(bytes));assert.equal(r.headers.get('content-type'),'text/markdown; charset=utf-8');assert.equal(r.headers.get('cache-control'),'private, no-store');parity++;
}
console.log(JSON.stringify({actual_workerd:true,passed,exact_native_output_parity:parity,actual_native_wasm:true,wasm_sha256:hash(wasmBytes),production:false}));
}finally{await mf.dispose();await rm(root,{recursive:true,force:true})}
