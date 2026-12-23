#!/usr/bin/env node
// Only used inside an isolated test HOME. Keep all coordination files outside Git.
import { readFileSync, writeFileSync, existsSync, appendFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';
const home=process.env.HOME;
if(dirname(process.argv[1])!==home || !existsSync(join(home,'fake-home')))process.exit(2);
if(process.argv[2]==='auth'){
  console.log(JSON.stringify({loggedIn:true}));
  process.exit(0);
}
const prompt=readFileSync(0,'utf8');
const id=prompt.match(/job-(alpha|beta|edit|dirty|pause|verify)/)?.[1] || 'edit';
const plan=prompt.startsWith('쿠우룸의 진행자');
const review=prompt.startsWith('이전 작업을 독립적으로');
const write=process.argv.includes('acceptEdits');
const role=plan?'plan':review?'review':write?'write':'inspect';
const path=join(home,id+'.log');
appendFileSync(path,JSON.stringify({role,dir:process.cwd()})+'\n');
let result='기존 파일과 요청 범위를 확인했습니다.';
if(plan) result=JSON.stringify({
  summary:'작업 범위를 확인한 뒤 수정합니다.',
  tasks:[
    {stepId:'inspect',agent:'claude',title:'변경 범위 확인',instruction:'기존 파일 확인',write:false,dependsOn:[]},
    {stepId:'edit',agent:'claude',title:'파일 수정',instruction:'요청한 파일만 편집',scope:'workspace',write:true,dependsOn:['inspect']},
  ],reviewer:'claude',
});
else if(write){
  writeFileSync(existsSync(join(home,'conflicting'))?'shared.txt':id+'.txt',id+' edited\n');
  writeFileSync(join(home,id+'.ready'),'ready');
  while(existsSync(join(home,'hold-'+id)))await wait(30);
  result='파일을 수정했습니다.';
}else if(review){
  const mark=join(home,'change-review');
  if(existsSync(mark))writeFileSync(readFileSync(mark,'utf8'),'// changed during review\n');
  const schema=JSON.parse(process.argv[process.argv.indexOf('--json-schema')+1]);
  const checks=schema.properties.checks.items.properties.id.enum.map(id=>({id,status:'passed',evidence:'edited file'}));
  result=JSON.stringify({message:'파일 내용을 직접 확인했습니다.',verdict:'PASS',checks});
}
console.log(JSON.stringify({type:'result',result}));
