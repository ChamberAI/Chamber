import test from 'node:test';
import assert from 'node:assert/strict';
import {sdkInfo,sdkInstructions,serverSDKs} from '../../packages/protocol/sdk-discovery.js';
import {arenaStarter} from '../../scripts/arena-starter.mjs';
import {Game,serverSpec} from '../../packages/protocol/game.js';
import {core} from '../../packages/protocol/node-core.js';
import {createServer} from 'node:http';
import {fileURLToPath} from 'node:url';
import {Client} from '@modelcontextprotocol/sdk/client/index.js';
import {StdioClientTransport} from '@modelcontextprotocol/sdk/client/stdio.js';

test('a running bridge refreshes the host SDK and blocks a stale import before release',async t=>{
  let sdk=[3],released=false;
  const job='4315b8a1-9390-4a50-89b3-25475ad67700';
  const host=createServer((req,res)=>{
    res.setHeader('Content-Type','application/json');
    if(req.url==='/health'){
      assert.equal(req.headers.authorization,undefined);
      return res.end(JSON.stringify({ok:true,protocol:'gnt/1',sdk}));
    }
    if(req.url.endsWith('/release'))released=true;
    res.end(JSON.stringify({live:{version:0,manifest:{}},draft:{base:0,job,manifest:{project:arenaStarter()}}}));
  });
  await new Promise(resolve=>host.listen(0,'127.0.0.1',resolve));
  t.after(()=>host.close());
  const client=new Client({name:'sdk-test',version:'1'});
  const path=p=>fileURLToPath(new URL(p,import.meta.url));
  await client.connect(new StdioClientTransport({command:process.execPath,args:[path('./server.js'),
    'http://127.0.0.1:'+host.address().port,path('../../examples/gate-rush/'),'import']}));
  t.after(()=>client.close());
  const call=(name,args={})=>client.callTool({name,arguments:args});
  assert.match(client.getInstructions(),/this host: 3/);
  sdk=[3,4];
  assert.equal(JSON.parse((await call('guide')).content[0].text).sdk.latest,4);
  const report=JSON.parse((await call('inspect',{include:['server.json']})).content[0].text);
  assert.equal(report.sdk.recommended,4);
  await call('login');
  sdk=[3,4,5];
  assert.equal(JSON.parse((await call('guide')).content[0].text).sdk.latest,5);
  sdk=[3,4,5,6];
  const result=await call('release',{world:'demo',base:0,job,confirm:true});
  assert.equal(result.isError,true);
  assert.match(result.content[0].text,/newer SDK/);
  assert.equal(released,false);
});

test('SDK negotiation accounts for offline, legacy and newer hosts',()=>{
  assert.equal(sdkInfo().latest,null);
  assert.equal(sdkInfo([3]).recommended,3);
  assert.equal(sdkInfo([4,3],3).recommended,3);
  assert.equal(sdkInfo([3],4).recommended,null);
  const future=sdkInfo([4,5,6,3,'unexpected']);
  assert.equal(future.updateRequired,true);
  assert.equal(future.latest,6);
  assert.equal(future.recommended,null);
  assert.equal(future.repository,'https://github.com/ChamberAI/Chamber');
  assert.ok(sdkInstructions(future).includes(future.repository+'/blob/main/docs/CREATOR.md'));
});

test('the public arena starter uses a checked, host-scored one-time checkpoint',()=>{
  const spec=serverSpec(arenaStarter());
  assert.equal(spec.sdk,serverSDKs.at(-1));
  const db=new Map();
  const game=new Game(spec,{load:k=>db.get(k),commit(k,v,s){db.set(k,v);db.set('shared',s)}},core);
  assert.equal(game.action('alice','checkpoint',10,10,1000),false);
  assert.equal(game.action('alice','checkpoint',0,0,2000),true);
  assert.equal(game.action('alice','checkpoint',0,0,3000),false);
  assert.equal(game.snapshot('alice').inventory.score,10);
  assert.equal(game.snapshot('bob').shared.score,1);
});

test('local scoring compiler accepts standalone WASM and preserves WAT support',async t=>{
  const path=p=>fileURLToPath(new URL(p,import.meta.url));
  const {existsSync,readFileSync}=await import('node:fs');
  if(!existsSync(path('../../target/release/compile-rule')))return t.skip('build chamber-core first');
  const host=createServer((req,res)=>res.end(JSON.stringify({ok:true,protocol:'gnt/1',sdk:[3,4,5]})));
  await new Promise(resolve=>host.listen(0,'127.0.0.1',resolve));
  t.after(()=>host.close());
  const client=new Client({name:'scoring-test',version:'1'});
  await client.connect(new StdioClientTransport({command:process.execPath,args:[path('./server.js'),
    'http://127.0.0.1:'+host.address().port,path('../../examples/gate-rush/'),'import']}));
  t.after(()=>client.close());
  const compile=args=>client.callTool({name:'compile_rule',arguments:args});
  const wat=readFileSync(path('../../examples/gate-rush/finish.wat'),'utf8');
  const wasmHex=JSON.parse(readFileSync(path('../../examples/gate-rush/server.json'))).programs.finish;
  for(const args of [{wat},{wasmHex}])assert.equal(JSON.parse((await compile(args)).content[0].text).program,wasmHex);
  for(const args of [{},{wat,wasmHex},{wasmHex:'00f'},{wasmHex:'0000'}])assert.equal((await compile(args)).isError,true);
});
