// `expect refusal` over the journal (agent-test.mjs), and what verify still reports after it (verify.mjs).
import { afterAll, test, expect } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { createServer } from 'node:http';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { refusalExpectation, runTests } from './agent-test.mjs';
import { refusalsOf } from './verify.mjs';
import { serveBuildTree } from '../host/web/serve.mjs';

test('expect refusal asserts an observed mutation failure and preserves unrelated wiring findings', () => {
  const lines=[
    't=1 refused reply saved; wall 3 ms: Not permitted',
    't=1 request 4 (saved) failed and is no longer pending: it ends unsent: Not permitted',
    't=2 refused reply saved; wall 2 ms: outside its shape',
    't=2 request 5 (saved) failed and is no longer pending: it is not retried: outside its shape',
    't=3 refused reply other; wall 1 ms: Not permitted',
    't=3 request 6 (other) failed and is no longer pending: it ends unsent: Not permitted',
    't=4 showModal absent refused: no dialog has that id',
    't=5 request 7 (resource) failed and is no longer pending: it keeps its last value: Offline',
  ];
  const first=refusalExpectation({lines:lines.slice(0,2)},'saved');
  expect(first).toEqual({expected:[lines[1],lines[0]]});
  expect(refusalsOf({lines},first.expected)).toEqual([
    'refused reply saved; wall 2 ms: outside its shape',
    'refused reply other; wall 1 ms: Not permitted',
    'showModal absent refused: no dialog has that id',
  ]);
  expect(refusalExpectation({lines},'resource')).toEqual({expected:[lines[7]]});
  expect(refusalExpectation({lines},'absent').message).toContain('no refused reply was observed');
  expect(refusalExpectation({lines:[]},'saved').message).toContain('clock data');
  // The same assertion cannot consume a refusal before the preceding assertion of the same slot's log cursor.
  expect(refusalExpectation({lines:lines.slice(2)},'saved').expected).toEqual([lines[3],lines[2]]);
  const synchronous='t=6 send saved failed: Refused on purpose; it ends unsent';
  const sync=refusalExpectation({lines:[...lines,synchronous]},'saved');
  expect(sync).toEqual({expected:[synchronous]});
  expect(refusalsOf({lines:[synchronous]},sync.expected)).toEqual([]);
  const repeated=[...lines.slice(0,2),...lines.slice(0,2)];
  expect(refusalsOf({lines:repeated},first.expected)).toEqual(['refused reply saved; wall 3 ms: Not permitted']);
  const mirror='exact: refused reply saved; wall 3 ms: Not permitted';
  expect(refusalsOf({lines:lines.slice(0,2),host:[mirror]},first.expected)).toEqual([]);
  expect(refusalsOf({lines:lines.slice(0,2),host:[mirror,mirror]},first.expected)).toEqual(['refused reply saved; wall 3 ms: Not permitted']);
  expect(refusalsOf({lines:repeated,host:[mirror,mirror,mirror]},[...first.expected,...first.expected])).toEqual(['refused reply saved; wall 3 ms: Not permitted']);
});

test('expect refusal of a resource takes each refusal of it for the latest reason, and a mutation takes one', () => {
  const refused=(t,id,name,why,next='it keeps its last value')=>[
    `t=${t} refused reply ${name}; wall ${id} ms: ${why}`,
    `t=${t} request ${id} (${name}) failed and is no longer pending: ${next}: ${why}`,
  ];
  const lines=[
    ...refused(5,1,'list#a1','UNEXPECTED'),
    ...refused(5,2,'other#a1','UNEXPECTED'),
    ...refused(6,3,'list#a1','NOT_SIGNED_IN'),
    ...refused(6,4,'list#a1','UNEXPECTED'),
  ];
  const {expected}=refusalExpectation({lines},'list#a1');
  expect(expected).toEqual([lines[7],lines[6],lines[1],lines[0]]);
  expect(refusalsOf({lines},expected)).toEqual([
    'refused reply other#a1; wall 2 ms: UNEXPECTED',
    'refused reply list#a1; wall 3 ms: NOT_SIGNED_IN',
  ]);
  const sends=[...refused(1,1,'saved','Not permitted','it ends unsent'),...refused(2,2,'saved','Not permitted','it ends unsent')];
  expect(refusalExpectation({lines:sends},'saved')).toEqual({expected:[sends[3],sends[2]]});
});

test('an authored expected refusal keeps a prior send value, skips then, and is accepted by verify', async () => {
  const dir=mkdtempSync(join(tmpdir(),'exact-expected-refusal-')), dist=join(dir,'dist'), file=join(dir,'app.test.contract');
  writeFileSync(join(dir,'app.json'),JSON.stringify({name:'Refusal',app:{id:'test.exact.refusal',name:'Refusal'},host:{},deploy:{}}));
  writeFileSync(join(dir,'app.contract'),`shape Saved
  value: string
component App
  state completions = 0
  resource list = load() as shape Saved else empty()
  mutation saved as shape Saved then completed
  derive stored = match saved { case some(value) => value.value, case none => "empty" }
  derive error = match failure(saved) { case some(value) => value.code, case none => "none" }
  action completed
    completions = completions + 1
  action accept
    send saved = write(false)
  action refuse
    send saved = write(true)
  action reload
    refresh list
  action refuseNow
    send saved = reject()
  view
    column
      button "Accept" press=accept testId="accept"
      button "Refuse" press=refuse testId="refuse"
      button "Refuse immediately" press=refuseNow testId="refuse-now"
      button "Reload" press=reload testId="reload"
      text list.value testId="list"
      text stored testId="stored"
      text error testId="error"
`);
  writeFileSync(join(dir,'app.ts'),`import type {Answer} from './app.contract.d.ts';
export const appId='test.exact.refusal';
export const grants='';
let loads=0;
export const answer: Answer=(_source,args)=>{
  const refused=()=>Object.assign(new Error('Refused on purpose'),{reason:'DENIED'});
  if(_source==='reject') throw refused();
  if(_source==='load') return Promise.resolve().then(()=>{
    if(loads++) throw refused();
    return {value:'loaded'};
  });
  return Promise.resolve().then(()=>{
    if(args[0]) throw refused();
    return {value:'kept'};
  });
};
`);
  writeFileSync(file,`test "a refused send keeps the previous reply"
  tap "accept"
  clock data
  expect text "stored" == "kept"
  expect state completions == 1
  tap "refuse"
  clock data
  expect refusal "saved"
  expect text "stored" == "kept"
  expect text "error" == "DENIED"
  expect state completions == 1

test "an expected refusal before reload does not accept the next journal"
  tap "refuse-now"
  clock data
  expect refusal "saved"
  reload
  tap "refuse-now"
  clock data
  expect text "error" == "DENIED"

test "one assertion takes a resource's refusals since the last"
  tap "reload"
  clock data
  tap "reload"
  clock data
  expect refusal "list"
  expect text "list" == "loaded"
`);
  const root=fileURLToPath(new URL('..',import.meta.url));
  const build=spawnSync(process.execPath,['host/web-js/build.mjs','refusal','--out',dist,'--render','none'],{cwd:root,env:{...process.env,EXACT_APP_DIR:dir},encoding:'utf8'});
  expect(build.status,build.stderr).toBe(0);
  const server=createServer((req,res)=>serveBuildTree(dist,req,res));
  await new Promise(ok=>server.listen(0,'127.0.0.1',ok));
  const findings=[], observed=[];
  try {
    const r=await runTests({host:'web',file,app:'caltrain',url:`http://127.0.0.1:${server.address().port}/`,atEnd:async(s,t)=>{
      const logs=await s.logs();
      observed.push(refusalsOf(logs).length);
      findings.push({expected:t.expectedRefusals,refused:refusalsOf(logs,t.expectedRefusals),lines:logs.lines});
      return {};
    }});
    expect(r.results.map(t=>t.failures)).toEqual([[],[],[]]);
    expect(r.passed).toBe(3);
    expect(observed).toHaveLength(3);
    expect(observed.every(count=>count>0)).toBe(true);
    expect(r.results.map(t=>t.end?.error)).toEqual([undefined,undefined,undefined]);
    expect(findings[0].refused).toEqual([]);
    expect(findings[1].expected).toEqual([]);
    expect(findings[1].refused).toEqual(['send saved failed: Refused on purpose; it ends unsent']);
    expect(findings[1].lines).toContain('t=0 send saved failed: Refused on purpose; it ends unsent');
    expect(findings[2].lines.filter(line=>/request \d+ \(list\) failed/.test(line))).toHaveLength(2);
    expect(findings[2].refused).toEqual([]);
  } finally { server.close(); rmSync(dir,{recursive:true,force:true}); }
},180_000);
