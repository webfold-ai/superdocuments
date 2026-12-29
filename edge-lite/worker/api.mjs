// Authenticated, supplied-content-only Superdocuments API. The conversion
// remains in the existing shared Rust text/HTML/calendar modules.
const MAX_IN=65536,MAX_OUT=262144;
const formatCodes=new Map([['txt',1],['text',1],['md',2],['markdown',2],['csv',3],['html',4],['htm',4],['xhtml',4],['vtt',5],['webvtt',5],['ics',6],['ical',6],['icalendar',6],['ifb',6]]);
const SAFE={'cache-control':'private, no-store','x-content-type-options':'nosniff','referrer-policy':'no-referrer','content-security-policy':"default-src 'none'; sandbox"};
const fail=(status,code,extra={})=>Response.json({error:{code}},{status,headers:{...SAFE,...extra}});
const keyShape=s=>typeof s==='string'&&/^[A-Za-z0-9_-]{32,128}$/.test(s);
export const ready=env=>env?.SUPERDOCUMENTS_API_ENABLED==='true'&&keyShape(env?.SUPERDOCUMENTS_API_KEY);
const sha=async b=>new Uint8Array(await crypto.subtle.digest('SHA-256',b));
const hex=b=>Array.from(b,x=>x.toString(16).padStart(2,'0')).join('');
async function keyMatches(req,key){
 if(req.headers.has('authorization')||req.headers.has('cookie'))return false;
 const candidate=req.headers.get('x-api-key');if(!keyShape(candidate))return false;
 const encode=new TextEncoder(),[a,b]=await Promise.all([sha(encode.encode(candidate)),sha(encode.encode(key))]);
 let mismatch=0;for(let i=0;i<32;i++)mismatch|=a[i]^b[i];return mismatch===0;
}
async function read(req){
 const n=req.headers.get('content-length');
 if(n!==null&&(!/^\d+$/.test(n)||Number(n)>MAX_IN))return null;
 if(!req.body)return new Uint8Array(0);
 const r=req.body.getReader(),buf=new Uint8Array(MAX_IN);let count=0;
 try{for(;;){const x=await r.read();if(x.done)break;if(count+x.value.byteLength>MAX_IN){await r.cancel();return null}buf.set(x.value,count);count+=x.value.byteLength}return buf.subarray(0,count)}finally{r.releaseLock()}
}
export function createApi(module){
 if(WebAssembly.Module.imports(module).length!==0)throw Error('unexpected native module imports');
 return {async fetch(req,env){
  const u=new URL(req.url);
  if(u.search||u.hash||!['/healthz','/v1/convert'].includes(u.pathname))return fail(404,'not_found');
  if(!ready(env))return fail(503,'service_unavailable');
  if(u.pathname==='/healthz'){
   if(req.method!=='GET')return fail(405,'method_not_allowed',{allow:'GET'});
   return Response.json({status:'ok',profile:'text-v1',formats:[...formatCodes.keys()],max_input_bytes:MAX_IN,max_output_bytes:MAX_OUT,ocr:false,storage:false},{headers:SAFE});
  }
  if(req.method!=='POST')return fail(405,'method_not_allowed',{allow:'POST'});
  let verified=false;try{verified=await keyMatches(req,env.SUPERDOCUMENTS_API_KEY)}catch{}
  if(!verified)return fail(401,'unauthorized');
  if(req.headers.get('content-type')!=='application/octet-stream'||req.headers.has('content-encoding'))return fail(415,'unsupported_media_type');
  const name=(req.headers.get('x-document-format')??'').toLowerCase(),format=formatCodes.get(name);
  if(!format)return fail(400,'unsupported_format');
  let input;try{input=await read(req)}catch{return fail(400,'invalid_body')}
  if(input===null)return fail(413,'input_limit');
  if(input.byteLength===0)return fail(400,'empty_document');
  try{
   const x=(await WebAssembly.instantiate(module,{})).exports,p=x.input_reserve(input.byteLength);
   if(!p||p+input.byteLength>x.memory.buffer.byteLength)return fail(503,'conversion_failed');
   new Uint8Array(x.memory.buffer,p,input.byteLength).set(input);
   const code=x.convert_document(format);
   if(code===2||code===4)return fail(413,'conversion_limit');
   if(code===1||code===3)return fail(400,'invalid_document');
   if(code!==0)return fail(503,'conversion_failed');
   const len=x.output_len(),offset=x.output_ptr();
   if(len>MAX_OUT||offset+len>x.memory.buffer.byteLength)return fail(503,'conversion_failed');
   const output=new Uint8Array(x.memory.buffer,offset,len).slice();
   // The native API produces UTF-8 Markdown; refuse unexpected bytes.
   new TextDecoder('utf-8',{fatal:true}).decode(output);
   return new Response(output,{status:200,headers:{...SAFE,'content-type':'text/markdown; charset=utf-8','content-disposition':'attachment; filename="document.md"',
    'x-superdocuments-edge-contract':'text-v1','x-superdocuments-format':name,'x-superdocuments-output-sha256':hex(await sha(output))}});
  }catch{return fail(503,'conversion_failed')}
 }};
}
