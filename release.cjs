// Run on the signing machine via publish.ps1. The private key arrives on stdin only.
const fs=require("node:fs"), crypto=require("node:crypto"), zlib=require("node:zlib");
const hash=b=>crypto.createHash('sha256').update(b).digest('hex');
const key=crypto.createPrivateKey({key:Buffer.from(fs.readFileSync(0,'utf8').trim(),'base64'),type:'pkcs8',format:'der'});
const pub=crypto.createPublicKey(key).export({format:'der',type:'spki'}).subarray(-32);
if(process.argv[2]==='--init'){fs.writeFileSync('update.pub',pub,{flag:'wx'});process.exit(0);}
if(!pub.equals(fs.readFileSync('update.pub')))throw Error("Signing key mismatch");
const version=fs.readFileSync('Cargo.toml','utf8').match(/^version="([\d.]+)"/m)[1];
const exe=fs.readFileSync('target/release/averec-desktop.exe');
const release={version,sha:hash(exe),size:exe.length,patches:{}};
fs.mkdirSync('updates',{recursive:true});
function pack(bytes){
 const data=zlib.gzipSync(bytes,{level:9,mtime:0});
 const sha=hash(data);
 fs.writeFileSync('updates/'+sha+'.bin',data);
 return {sha,size:data.length};
}
// Find matching spans at arbitrary new offsets, referencing aligned old blocks.
function delta(old,now){
 const block=32;
 const index=new Map();
 for(let i=0;i+block<=old.length;i+=block){
   const k=old.readUInt32LE(i)^old.readUInt32LE(i+16);
   if(!index.has(k))index.set(k,i);
 }
 const parts=[];
 function emit(pos,n){
    const tag=Buffer.alloc(8);tag.writeUInt32LE(pos);tag.writeUInt32LE(n,4);parts.push(tag);
 }
 function literal(a,b){if(a<b){emit(0xffffffff,b-a);parts.push(now.subarray(a,b));}}
 let start=0;
 for(let i=0;i+block<=now.length;){
   const offset=index.get(now.readUInt32LE(i)^now.readUInt32LE(i+16));
   if(offset===undefined||!old.subarray(offset,offset+block).equals(now.subarray(i,i+block))){i++;continue;}
   let n=block, back=0;
   while(back<offset&&i-back>start&&old[offset-back-1]===now[i-back-1])back++;
   while(offset+n<old.length&&i+n<now.length&&old[offset+n]===now[i+n])n++;
   literal(start,i-back);emit(offset-back,n+back);i+=n;start=i;
 }
 literal(start,now.length);return Buffer.concat(parts);
}
release.full=pack(exe);
for(const file of process.argv.slice(2)){
 const old=fs.readFileSync(file);
 if(hash(old)===release.sha)continue;
 const payload=pack(delta(old,exe));
 if(payload.size<release.full.size)release.patches[hash(old)]=payload;
}
const body=JSON.stringify(release);
const signature=crypto.sign(null,Buffer.from(body),key).toString('hex');
fs.writeFileSync('updates/latest.json',JSON.stringify({body,signature})+'\n');
console.log(release);
