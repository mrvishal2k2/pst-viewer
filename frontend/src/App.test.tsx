import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import App from './App';
import type { ArchiveSnapshot } from './types';

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

it('serializes switching and scopes the remounted workspace to its archive',async () => {
  const a={archive_id:'a',name:'first.pst',path:'/first.pst',open:true,indexing:false,indexed:0,total:0,progress:1,warnings:0,error:null,counts:{}};
  const b={...a,archive_id:'b',name:'second.pst',path:'/second.pst'};
  let current='a';
  let finish:()=>void=()=>{};
  const gate=new Promise<void>((resolve)=>{finish=resolve;});
  const inventory=():ArchiveSnapshot=>({active_id:current,archives:[a,b],recent:[],max_open:5,startup_error:null});
  const fetcher=vi.fn(async (input:string) => {
    const url=new URL(input,'http://localhost');
    let value:unknown={};
    if(url.pathname==='/api/archives') value=inventory();
    else if(url.pathname==='/api/archives/b/activate') { await gate; current='b'; value=b; }
    else if(url.pathname==='/api/overview') value={status:url.searchParams.get('archive_id')==='b'?b:a,folders:[]};
    else if(url.pathname==='/api/threads') value={items:[],total:0,offset:0,limit:500};
    return new Response(JSON.stringify(value),{status:200,headers:{'Content-Type':'application/json'}});
  });
  vi.stubGlobal('fetch',fetcher);
  render(<App/>);
  const select=await screen.findByLabelText(/Open archives/);
  fireEvent.change(select,{target:{value:'b'}});
  await waitFor(()=>expect(screen.getByRole('button',{name:'Open file'})).toBeDisabled());
  finish();
  await waitFor(()=>expect(screen.getByLabelText(/Open archives/)).toHaveValue('b'));
  await waitFor(()=>expect(fetcher.mock.calls.some(([url])=>String(url).includes('/api/threads?')&&String(url).includes('archive_id=b'))).toBe(true));
  expect(screen.getByRole('button',{name:'Open file'})).toBeEnabled();
});
