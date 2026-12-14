#!/usr/bin/env node
// Test-only Serve process. Advertise a private DNS name and record the
// native app's loopback target. This never opens a listener or a tunnel.
import {existsSync,readFileSync,writeFileSync,unlinkSync} from 'node:fs';
import {dirname} from 'node:path';
import {realpathSync} from 'node:fs';
if(realpathSync(dirname(process.argv[1]))!==realpathSync(process.env.HOME)||!existsSync('project/.fixture'))process.exit(2);
const args=process.argv.slice(2);
const target='fake-target';
const host='mac.mock.ts.net:8444';
function print(row){console.log(JSON.stringify(row));}
if(args.join(' ')==='status --json'){
  print({BackendState:'Running',Self:{DNSName:'mac.mock.ts.net.'}});
}else if(args.join(' ')==='serve status --json'){
  if(existsSync('conflict'))print({TCP:{8444:{HTTPS:true}}});
  else if(!existsSync(target))print({});
  else print({Foreground:{active:{TCP:{8444:{HTTPS:true}},Web:{[host]:{Handlers:{'/':{Proxy:readFileSync(target,'utf8')}}}}}}});
}else if(args.length===3&&args[0]==='serve'&&args[1]==='--https=8444'&&/^http:\/\/127\.0\.0\.1:\d+$/.test(args[2])){
  writeFileSync(target,args[2]);
  process.on('SIGTERM',()=>{unlinkSync(target);process.exit(0);});
  setInterval(()=>{},60000);
}else process.exit(1);
