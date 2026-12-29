import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {resolve} from 'node:path';
import {createHash} from 'node:crypto';
import {createApi} from '../worker/api.mjs';
const out=resolve(process.env.EDGE_BUILD_DIR??'out'),wasmBytes=readFileSync(resolve(out,'superdocuments_edge.wasm')),module=new WebAssembly.Module(wasmBytes),api=createApi(module);
const key='fixture-only-0123456789abcdef0123456789abcdef',env={SUPERDOCUMENTS_API_ENABLED:'true',SUPERDOCUMENTS_API_KEY:key},url='https://example.invalid/v1/convert';
const codes={txt:1,md:2,csv:3,html:4,vtt:5,ics:6},hash=x=>createHash('sha256').update(x).digest('hex');
const raw=(format,data,headers={},target=url)=>new Request(target,{method:'POST',headers:{'content-type':'application/octet-stream','x-document-format':format,'x-api-key':key,...headers},body:data});
let passed=0,parity=0;
const check=async(p,status)=>{const r=await p;assert.equal(r.status,status,await r.clone().text());passed++;return r};
await check(api.fetch(raw('txt','x'),{}),503);
await check(api.fetch(raw('txt','x'),{...env,SUPERDOCUMENTS_API_KEY:'short'}),503);
await check(api.fetch(raw('txt','x',{'x-api-key':''}),env),401);
await check(api.fetch(raw('txt','x',{'x-api-key':'wrong-0123456789abcdef0123456789abcdef'}),env),401);
await check(api.fetch(raw('txt','x',{authorization:'Bearer not-a-session'}),env),401);
await check(api.fetch(raw('txt','x',{cookie:'session=not-forwarded'}),env),401);
await check(api.fetch(raw('txt','x',{},url+'?url=https://example.invalid'),env),404);
await check(api.fetch(new Request('https://example.invalid/'),env),404);
await check(api.fetch(new Request(url),env),405);
await check(api.fetch(raw('txt','x',{'content-encoding':'gzip'}),env),415);
await check(api.fetch(raw('txt','x',{'content-type':'text/plain'}),env),415);
await check(api.fetch(raw('docx','x'),env),400);await check(api.fetch(raw('pdf','x'),env),400);
await check(api.fetch(raw('txt',''),env),400);await check(api.fetch(raw('txt',new Uint8Array(65537)),env),413);
await check(api.fetch(raw('csv','a,b\n"unfinished'),env),400);
await check(api.fetch(raw('txt',new Uint8Array([255])),env),400);
await check(api.fetch(new Request('https://example.invalid/healthz'),env),200);
for(const [format,text] of [
 ['txt','Pure text Café 🦅'],['md','# Markdown\n\nText'],['csv','city,count\nHobart,2\nLaunceston,3\n'],
 ['html','<h1>Title</h1><p>Native</p>'],['vtt','WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nCaption\n'],
 ['ics','BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nSUMMARY:Meeting\r\nDTSTART:20261227T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n']]){
 const r=await check(api.fetch(raw(format,text),env),200),bytes=Buffer.from(await r.arrayBuffer());
 const x=(await WebAssembly.instantiate(module,{})).exports,b=Buffer.from(text),p=x.input_reserve(b.length);
 new Uint8Array(x.memory.buffer,p,b.length).set(b);assert.equal(x.convert_document(codes[format]),0);
 assert.deepEqual(bytes,Buffer.from(new Uint8Array(x.memory.buffer,x.output_ptr(),x.output_len())));
 assert.equal(r.headers.get('x-superdocuments-output-sha256'),hash(bytes));assert.equal(r.headers.get('content-type'),'text/markdown; charset=utf-8');assert.equal(r.headers.get('cache-control'),'private, no-store');parity++;
}
console.log(JSON.stringify({passed,exact_native_output_parity:parity,actual_native_wasm:true,wasm_sha256:hash(wasmBytes),node:process.version}));
