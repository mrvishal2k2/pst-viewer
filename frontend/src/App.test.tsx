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

it('switches to a fast-indexed browsed archive and renders its threads', async () => {
  const initial={archive_id:'a',name:'recent.pst',path:'/recent.pst',open:true,indexing:false,indexed:1,total:1,progress:1,warnings:0,error:null,counts:{mail:1,threads:1}};
  const picked={archive_id:'b',name:'workplace-full.pst',path:'/samples/workplace-full.pst',open:true,indexing:false,indexed:15,total:15,progress:1,warnings:0,error:null,counts:{mail:6,threads:4}};
  let active=initial;
  let list=[initial];
  const threadItem={key:'conv:1',subject:'Q4 Release Readiness',message_count:3,unread_count:2,has_attachments:false,latest_at:'2026-12-02T08:45:00Z',participants:['Alice Chen'],snippet:'Locking the release branch'};
  const fetcher=vi.fn(async (input:string) => {
    const url=new URL(input,'http://localhost');
    if(url.pathname==='/api/archives') return new Response(JSON.stringify({active_id:active.archive_id,archives:list,recent:[{name:'recent.pst',path:'/recent.pst'}],max_open:5,startup_error:null}),{status:200,headers:{'Content-Type':'application/json'}});
    if(url.pathname==='/api/pick') return new Response(JSON.stringify({path:'/samples/workplace-full.pst'}),{status:200,headers:{'Content-Type':'application/json'}});
    if(url.pathname==='/api/open') { active=picked; list=[initial,picked]; return new Response(JSON.stringify(picked),{status:200,headers:{'Content-Type':'application/json'}}); }
    if(url.pathname==='/api/overview') {
      const id=url.searchParams.get('archive_id');
      return new Response(JSON.stringify({status:id==='b'?picked:initial,folders:[]}),{status:200,headers:{'Content-Type':'application/json'}});
    }
    if(url.pathname==='/api/threads') {
      const id=url.searchParams.get('archive_id');
      const items=id==='b'?[threadItem]:[];
      return new Response(JSON.stringify({items,total:items.length,offset:0,limit:500}),{status:200,headers:{'Content-Type':'application/json'}});
    }
    return new Response(JSON.stringify({}),{status:200,headers:{'Content-Type':'application/json'}});
  });
  vi.stubGlobal('fetch',fetcher);
  render(<App/>);
  await screen.findByLabelText(/Open archives/);
  fireEvent.click(screen.getByRole('button',{name:'Open file'}));
  fireEvent.click(screen.getByRole('button',{name:/Browse/}));
  expect(await screen.findByText('Q4 Release Readiness')).toBeInTheDocument();
  expect(screen.getByLabelText(/Open archives/)).toHaveValue('b');
});

it('keeps ArrowDown inside the reader and exposes Close + Retry on reader errors', async () => {
  const archiveStatus = {archive_id:'a',name:'work.pst',path:'/work.pst',open:true,indexing:false,indexed:2,total:2,progress:1,warnings:0,error:null,counts:{mail:2,threads:2}};
  const t1 = {key:'conv:1',subject:'First Thread',message_count:1,unread_count:1,has_attachments:false,latest_at:'2026-12-02T08:45:00Z',participants:['Alice'],snippet:'One',folder_path:'Inbox',is_read:false,important:false};
  const t2 = {key:'conv:2',subject:'Second Thread',message_count:1,unread_count:0,has_attachments:false,latest_at:'2026-12-01T08:45:00Z',participants:['Bob'],snippet:'Two',folder_path:'Inbox',is_read:true,important:false};
  let failThread2 = true;
  const fetcher = vi.fn(async (input:string) => {
    const url = new URL(input, 'http://localhost');
    if (url.pathname === '/api/archives') return new Response(JSON.stringify({active_id:'a',archives:[archiveStatus],recent:[],max_open:5,startup_error:null}),{status:200,headers:{'Content-Type':'application/json'}});
    if (url.pathname === '/api/overview') return new Response(JSON.stringify({status:archiveStatus,folders:[]}),{status:200,headers:{'Content-Type':'application/json'}});
    if (url.pathname === '/api/threads') return new Response(JSON.stringify({items:[t1,t2],total:2,offset:0,limit:500}),{status:200,headers:{'Content-Type':'application/json'}});
    if (url.pathname === '/api/threads/conv%3A1') {
      return new Response(JSON.stringify({key:'conv:1',subject:'First Thread',messages:[{id:'m1',folder_id:'f1',folder_path:'Inbox',subject:'First Thread',sender_name:'Alice',sender_email:'a@x.test',sent_at:'2026-12-02T08:45:00Z',received_at:null,is_read:false,importance:'normal',kind:'mail',message_class:'IPM.Note',size:100,has_attachments:false,attachment_count:0,attachment_names:[],snippet:'One',to:['You'],cc:[],start_at:null,end_at:null,location:'',organizer:'',is_recurring:false,is_all_day:false,flag_status:'',contact_name:'',contact_email:'',contact_phone:'',contact_mobile:'',contact_company:'',contact_title:'',contact_department:'',contact_office:'',contact_manager:'',task_status:'',task_percent:null,task_owner:'',is_complete:false,completed_at:null,recurrence:null,body_kind:'text',body_html:'',quoted_html:'',body_text:'Long body',quoted_text:'',headers:'',attachments:[]}]}),{status:200,headers:{'Content-Type':'application/json'}});
    }
    if (url.pathname === '/api/threads/conv%3A2') {
      if (failThread2) return new Response(JSON.stringify({detail:'Damaged item'}),{status:500,headers:{'Content-Type':'application/json'}});
      return new Response(JSON.stringify({key:'conv:2',subject:'Second Thread',messages:[{id:'m2',folder_id:'f1',folder_path:'Inbox',subject:'Second Thread',sender_name:'Bob',sender_email:'b@x.test',sent_at:'2026-12-01T08:45:00Z',received_at:null,is_read:true,importance:'normal',kind:'mail',message_class:'IPM.Note',size:100,has_attachments:false,attachment_count:0,attachment_names:[],snippet:'Two',to:['You'],cc:[],start_at:null,end_at:null,location:'',organizer:'',is_recurring:false,is_all_day:false,flag_status:'',contact_name:'',contact_email:'',contact_phone:'',contact_mobile:'',contact_company:'',contact_title:'',contact_department:'',contact_office:'',contact_manager:'',task_status:'',task_percent:null,task_owner:'',is_complete:false,completed_at:null,recurrence:null,body_kind:'text',body_html:'',quoted_html:'',body_text:'Recovered body',quoted_text:'',headers:'',attachments:[]}]}),{status:200,headers:{'Content-Type':'application/json'}});
    }
    return new Response(JSON.stringify({}),{status:200,headers:{'Content-Type':'application/json'}});
  });
  vi.stubGlobal('fetch', fetcher);
  const { container } = render(<App />);
  fireEvent.click(await screen.findByText('First Thread'));
  expect(await screen.findByText('Long body')).toBeInTheDocument();

  const article = container.querySelector('.reader .message-card') as HTMLElement;
  fireEvent.keyDown(article, { key: 'ArrowDown' });
  expect(screen.getByText('Long body')).toBeInTheDocument();

  fireEvent.keyDown(window, { key: 'j' });
  expect(await screen.findByRole('button', { name: 'Retry' })).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Close reader' })).toBeInTheDocument();

  failThread2 = false;
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }));
  expect(await screen.findByText('Recovered body')).toBeInTheDocument();
});

it('shows an Undo toast after closing an archive and reopens it when clicked', async () => {
  const archiveStatus = {archive_id:'a',name:'work.pst',path:'/tmp/work.pst',open:true,indexing:false,indexed:1,total:1,progress:1,warnings:0,error:null,counts:{mail:1,threads:1}};
  let archives = [archiveStatus];
  let activeId: string | null = 'a';
  const fetcher = vi.fn(async (input: string, init?: RequestInit) => {
    const url = new URL(input, 'http://localhost');
    if (url.pathname === '/api/archives' && (!init?.method || init.method === 'GET')) {
      return new Response(JSON.stringify({active_id:activeId,archives,recent:[],max_open:5,startup_error:null}),{status:200,headers:{'Content-Type':'application/json'}});
    }
    if (url.pathname === '/api/archives/a' && init?.method === 'DELETE') {
      archives = [];
      activeId = null;
      return new Response(null, { status: 204 });
    }
    if (url.pathname === '/api/open') {
      archives = [archiveStatus];
      activeId = 'a';
      return new Response(JSON.stringify(archiveStatus),{status:200,headers:{'Content-Type':'application/json'}});
    }
    if (url.pathname === '/api/overview') {
      return new Response(JSON.stringify({status:activeId ? archiveStatus : {open:false,path:null,name:null,indexing:false,indexed:0,total:0,progress:0,warnings:0,error:null,counts:{}},folders:[]}),{status:200,headers:{'Content-Type':'application/json'}});
    }
    if (url.pathname === '/api/threads') return new Response(JSON.stringify({items:[],total:0,offset:0,limit:500}),{status:200,headers:{'Content-Type':'application/json'}});
    return new Response(JSON.stringify({}),{status:200,headers:{'Content-Type':'application/json'}});
  });
  vi.stubGlobal('fetch', fetcher);
  render(<App />);
  fireEvent.click(await screen.findByRole('button', { name: 'Close' }));
  expect(await screen.findByText('Closed work.pst')).toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Reopen' }));
  await waitFor(() => expect(fetcher.mock.calls.some(([u]) => String(u).includes('/api/open'))).toBe(true));
});

it('clears the open reader selection when switching sidebar views and cleans up splitter drag on blur', async () => {
  const archiveStatus = {archive_id:'a',name:'work.pst',path:'/tmp/work.pst',open:true,indexing:false,indexed:2,total:2,progress:1,warnings:0,error:null,counts:{mail:1,contact:1,threads:1}};
  const t1 = {key:'conv:1',subject:'Release Signoff',message_count:1,unread_count:0,has_attachments:false,latest_at:'2026-12-02T08:45:00Z',participants:['Alice'],snippet:'Ready',folder_path:'Inbox',is_read:true,important:false};
  const fetcher = vi.fn(async (input:string) => {
    const url = new URL(input, 'http://localhost');
    if (url.pathname === '/api/archives') return new Response(JSON.stringify({active_id:'a',archives:[archiveStatus],recent:[],max_open:5,startup_error:null}),{status:200,headers:{'Content-Type':'application/json'}});
    if (url.pathname === '/api/overview') return new Response(JSON.stringify({status:archiveStatus,folders:[]}),{status:200,headers:{'Content-Type':'application/json'}});
    if (url.pathname === '/api/threads') return new Response(JSON.stringify({items:[t1],total:1,offset:0,limit:500}),{status:200,headers:{'Content-Type':'application/json'}});
    if (url.pathname === '/api/threads/conv%3A1') {
      return new Response(JSON.stringify({key:'conv:1',subject:'Release Signoff',messages:[{id:'m1',folder_id:'f1',folder_path:'Inbox',subject:'Release Signoff',sender_name:'Alice',sender_email:'a@x.test',sent_at:'2026-12-02T08:45:00Z',received_at:null,is_read:true,importance:'normal',kind:'mail',message_class:'IPM.Note',size:100,has_attachments:false,attachment_count:0,attachment_names:[],snippet:'Ready',to:['You'],cc:[],start_at:null,end_at:null,location:'',organizer:'',is_recurring:false,is_all_day:false,flag_status:'',contact_name:'',contact_email:'',contact_phone:'',contact_mobile:'',contact_company:'',contact_title:'',contact_department:'',contact_office:'',contact_manager:'',task_status:'',task_percent:null,task_owner:'',is_complete:false,completed_at:null,recurrence:null,body_kind:'text',body_html:'',quoted_html:'',body_text:'Signoff body text',quoted_text:'',headers:'',attachments:[]}]}),{status:200,headers:{'Content-Type':'application/json'}});
    }
    if (url.pathname === '/api/messages') return new Response(JSON.stringify({items:[],total:0,offset:0,limit:500}),{status:200,headers:{'Content-Type':'application/json'}});
    return new Response(JSON.stringify({}),{status:200,headers:{'Content-Type':'application/json'}});
  });
  vi.stubGlobal('fetch', fetcher);
  const { container } = render(<App />);

  fireEvent.click(await screen.findByText('Release Signoff'));
  expect(await screen.findByText('Signoff body text')).toBeInTheDocument();

  // Switching to Contacts must clear the previously open mail item
  fireEvent.click(screen.getByRole('button', { name: /Contacts/ }));
  expect(await screen.findByText('Select a contact')).toBeInTheDocument();
  expect(screen.queryByText('Signoff body text')).toBeNull();

  // Splitter pointer drag should clean up window listeners cleanly on blur
  const splitter = container.querySelector('.splitter') as HTMLElement;
  const ws = container.querySelector('.workspace') as HTMLElement;
  vi.spyOn(ws, 'getBoundingClientRect').mockReturnValue({
    left: 0, top: 0, width: 1000, height: 600, right: 1000, bottom: 600, x: 0, y: 0, toJSON: () => ({}),
  });
  const addSpy = vi.spyOn(window, 'addEventListener');
  const removeSpy = vi.spyOn(window, 'removeEventListener');
  fireEvent.pointerDown(splitter, { pointerId: 7, clientX: 400 });
  expect(addSpy.mock.calls.some(([type]) => type === 'pointermove')).toBe(true);
  fireEvent(window, new Event('blur'));
  expect(removeSpy.mock.calls.some(([type]) => type === 'pointermove')).toBe(true);
});

it('clears stale list items immediately while the next view fetch is still pending', async () => {
  const archiveStatus = {archive_id:'a',name:'work.pst',path:'/tmp/work.pst',open:true,indexing:false,indexed:2,total:2,progress:1,warnings:0,error:null,counts:{task:1,contact:1,threads:0}};
  const taskItem = {id:'t1',folder_id:'tasks',folder_path:'Tasks',subject:'Audit licenses',sender_name:'',sender_email:'',sent_at:'2026-12-01T08:00:00Z',received_at:null,is_read:true,importance:'normal',kind:'task',message_class:'IPM.Task',size:120,has_attachments:false,attachment_count:0,attachment_names:[],snippet:'Task snippet',to:[],cc:[],start_at:null,end_at:null,location:'',organizer:'',is_recurring:false,is_all_day:false,flag_status:'',contact_name:'',contact_email:'',contact_phone:'',contact_mobile:'',contact_company:'',contact_title:'',contact_department:'',contact_office:'',contact_manager:'',task_status:'In progress',task_percent:60,task_owner:'Bob',is_complete:false,completed_at:null,recurrence:null};
  const contactItem = {...taskItem,id:'c1',folder_path:'Contacts',subject:'David Kim',kind:'contact',message_class:'IPM.Contact',contact_name:'David Kim',contact_company:'Example Corp'};
  let releaseContacts: () => void = () => {};
  const contactsGate = new Promise<void>((resolve) => { releaseContacts = resolve; });

  const fetcher = vi.fn(async (input:string) => {
    const url = new URL(input, 'http://localhost');
    if (url.pathname === '/api/archives') return new Response(JSON.stringify({active_id:'a',archives:[archiveStatus],recent:[],max_open:5,startup_error:null}),{status:200,headers:{'Content-Type':'application/json'}});
    if (url.pathname === '/api/overview') return new Response(JSON.stringify({status:archiveStatus,folders:[]}),{status:200,headers:{'Content-Type':'application/json'}});
    if (url.pathname === '/api/threads') return new Response(JSON.stringify({items:[],total:0,offset:0,limit:500}),{status:200,headers:{'Content-Type':'application/json'}});
    if (url.pathname === '/api/messages' && url.searchParams.get('kind') === 'task') {
      return new Response(JSON.stringify({items:[taskItem],total:1,offset:0,limit:500}),{status:200,headers:{'Content-Type':'application/json'}});
    }
    if (url.pathname === '/api/messages' && url.searchParams.get('kind') === 'contact') {
      await contactsGate;
      return new Response(JSON.stringify({items:[contactItem],total:1,offset:0,limit:500}),{status:200,headers:{'Content-Type':'application/json'}});
    }
    return new Response(JSON.stringify({}),{status:200,headers:{'Content-Type':'application/json'}});
  });
  vi.stubGlobal('fetch', fetcher);
  render(<App />);

  await screen.findByLabelText(/Open archives/);
  await screen.findByRole('heading', { level: 1, name: 'All mail' });
  fireEvent.click(screen.getByRole('button', { name: /Tasks/ }));
  expect(await screen.findByText('Audit licenses')).toBeInTheDocument();

  fireEvent.click(screen.getByRole('button', { name: /Contacts/ }));
  expect(screen.queryByText('Audit licenses')).toBeNull();

  releaseContacts();
  expect(await screen.findByText('David Kim')).toBeInTheDocument();
});
