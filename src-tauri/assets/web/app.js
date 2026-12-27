'use strict';
// Lumen in a browser: reads and writes the chats of the computer that serves this page (src/phone.rs).
const $=id=>document.getElementById(id);
const ICON={side:'<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9.5 4v16"/>',plus:'<path d="M12 5v14M5 12h14"/>',search:'<circle cx="11" cy="11" r="7"/><path d="m21 21-4.3-4.3"/>',updown:'<path d="m8 9 4-4 4 4M8 15l4 4 4-4"/>',edit:'<path d="M12 20h9M16.5 3.5a2.1 2.1 0 1 1 3 3L7 19l-4 1 1-4z"/>',more:'<circle cx="5" cy="12" r="1.2"/><circle cx="12" cy="12" r="1.2"/><circle cx="19" cy="12" r="1.2"/>',down:'<path d="m6 9 6 6 6-6"/>',clip:'<path d="m21 11.5-8.6 8.6a5.5 5.5 0 0 1-7.8-7.8l8.6-8.6a3.7 3.7 0 0 1 5.2 5.2l-8.6 8.6a1.8 1.8 0 0 1-2.6-2.6l7.9-7.9"/>',brain:'<path d="M9.5 2A2.5 2.5 0 0 0 7 4.5v.3A3 3 0 0 0 4.6 9 3 3 0 0 0 4 14.4 3 3 0 0 0 7 19a2.5 2.5 0 0 0 5 .5V4.5A2.5 2.5 0 0 0 9.5 2zM14.5 2A2.5 2.5 0 0 1 17 4.5v.3A3 3 0 0 1 19.4 9a3 3 0 0 1 .6 5.4A3 3 0 0 1 17 19a2.5 2.5 0 0 1-5 .5"/>',globe:'<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18"/>',telescope:'<path d="m10 14 2 7M14 14l-2 7M4.5 13.5 3 11l14-8 3 5.2-14 8z"/><path d="m13 5 3 5.2"/>',folder:'<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',stop:'<rect x="7" y="7" width="10" height="10" rx="2"/>',send:'<path d="M12 19V5M5 12l7-7 7 7"/>',copy:'<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15V5a2 2 0 0 1 2-2h10"/>',check:'<path d="M20 6 9 17l-5-5"/>',again:'<path d="M21 12a9 9 0 1 1-2.6-6.4L21 8"/><path d="M21 3v5h-5"/>',trash:'<path d="M3 6h18M8 6V4h8v2M19 6l-1 14H6L5 6"/>',pin:'<path d="M12 17v5M9 3h6l-1 6 4 4H6l4-4z"/>',x:'<path d="M18 6 6 18M6 6l12 12"/>',save:'<path d="M12 3v12M7 10l5 5 5-5M5 21h14"/>',file:'<path d="M14 3H6a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9z"/><path d="M14 3v6h6"/>',cube:'<path d="M21 16V8l-9-5-9 5v8l9 5 9-5z"/><path d="M3.3 7.5 12 12l8.7-4.5M12 22V12"/>'};
const svg=n=>'<svg viewBox="0 0 24 24" aria-hidden="true">'+ICON[n]+'</svg>';
for(const e of document.querySelectorAll('[data-i]'))e.innerHTML=svg(e.dataset.i);
// h('div.cls', {props}, children…)
function h(tag,props,...kids){
  const [t,...cls]=tag.split('.'),e=document.createElement(t);if(cls.length)e.className=cls.join(' ');
  for(const k in props||{}){if(k==='aria')for(const a in props.aria)e.setAttribute('aria-'+a,props.aria[a]);else e[k]=props[k]}
  e.append(...kids.filter(k=>k!=null&&k!==false));return e;
}
const ic=n=>h('i',{innerHTML:svg(n)});
const ib=(n,label,onclick)=>h('button.ib',{type:'button',innerHTML:svg(n),title:label,aria:{label},onclick});
const store={get:k=>{try{return localStorage.getItem(k)||''}catch(e){return ''}},set:(k,v)=>{try{localStorage.setItem(k,v)}catch(e){}}};
const phone=matchMedia('(max-width:820px)'),touch=matchMedia('(hover:none)');
const hash=()=>new URLSearchParams(location.hash.slice(1));

let key=store.get('lumen-key');
if(hash().get('key')){key=hash().get('key');store.set('lumen-key',key);history.replaceState(null,'','/')}
let S={chats:[],models:[],projects:[]},open=null,chat=null,project=null,near=true,files=[],pics=new Map(),live=null,listTimer=0,hits=null;

// ---------- the computer
class Lost extends Error{}
async function call(path,body,signal){
  let r;
  try{r=await fetch('/lumen/'+path,{method:body===undefined?'GET':'POST',headers:{Authorization:'Bearer '+key},body:body===undefined?undefined:JSON.stringify(body),signal})}
  catch(e){if(e.name==='AbortError')throw e;throw new Lost('Can’t reach the computer. Is Lumen running there?')}
  if(r.status===401||r.status===403){connect('That key wasn’t accepted. Scan the QR code again, or type the key.');throw new DOMException('','AbortError')}
  if(!r.ok){let m='Something went wrong';try{m=(await r.json()).error.message}catch(e){}throw new Error(m)}
  return r;
}
const get=async p=>(await call(p)).json();
const post=async(p,b)=>(await call(p,b||{})).json();
const oops=e=>{if(e&&e.name!=='AbortError')toast(e.message||'Something went wrong')};
let toastTimer;
function toast(t){$('toast').textContent=t;$('toast').classList.add('on');clearTimeout(toastTimer);toastTimer=setTimeout(()=>$('toast').classList.remove('on'),Math.max(2200,t.length*55))}
function connect(why){stopLive();clearTimeout(listTimer);if(why)$('why').textContent=why;$('app').hidden=true;$('connect').hidden=false}
$('connect').onsubmit=e=>{e.preventDefault();key=$('key').value.trim();store.set('lumen-key',key);$('key').value='';start()};
async function copy(text){
  try{await navigator.clipboard.writeText(text)}
  catch(e){const t=h('textarea',{value:text});t.style.position='fixed';t.style.opacity='0';(document.querySelector('dialog[open]')||document.body).append(t);t.select();document.execCommand('copy');t.remove()}
}
const copier=(label,text)=>{const b=ib('copy',label,async()=>{await copy(typeof text==='function'?text():text);b.innerHTML=svg('check');setTimeout(()=>b.innerHTML=svg('copy'),1400)});return b};

// ---------- Markdown: everything is escaped first; only http(s) links become links
const esc=s=>s.replace(/[&<>"']/g,c=>'&#'+c.charCodeAt(0)+';');
const TEX={alpha:'α',beta:'β',gamma:'γ',delta:'δ',epsilon:'ε',varepsilon:'ε',theta:'θ',lambda:'λ',mu:'μ',nu:'ν',pi:'π',rho:'ρ',sigma:'σ',tau:'τ',phi:'φ',varphi:'φ',chi:'χ',psi:'ψ',omega:'ω',eta:'η',xi:'ξ',zeta:'ζ',kappa:'κ',Gamma:'Γ',Delta:'Δ',Theta:'Θ',Lambda:'Λ',Pi:'Π',Sigma:'Σ',Phi:'Φ',Psi:'Ψ',Omega:'Ω',times:'×',cdot:'·',div:'÷',pm:'±',mp:'∓',leq:'≤',le:'≤',geq:'≥',ge:'≥',neq:'≠',ne:'≠',approx:'≈',equiv:'≡',sim:'∼',propto:'∝',infty:'∞',sum:'∑',prod:'∏',int:'∫',partial:'∂',nabla:'∇',sqrt:'√',to:'→',rightarrow:'→',Rightarrow:'⇒',implies:'⇒',iff:'⇔',leftarrow:'←',leftrightarrow:'↔',mapsto:'↦',in:'∈',notin:'∉',subset:'⊂',subseteq:'⊆',cup:'∪',cap:'∩',emptyset:'∅',forall:'∀',exists:'∃',neg:'¬',land:'∧',lor:'∨',ldots:'…',cdots:'⋯',dots:'…',quad:'  ',qquad:'    ',circ:'∘',degree:'°',angle:'∠',perp:'⊥',parallel:'∥',langle:'⟨',rangle:'⟩',mid:'|',hbar:'ℏ',ell:'ℓ'};
function math(s,big){
  s=s.replace(/\\(text|mathrm|mathbf|mathit|operatorname|mathbb|mathcal|boxed)\s*\{([^{}]*)\}/g,'$2').replace(/\\(left|right|displaystyle|limits)\b/g,'').replace(/\\\\/g,'\n').replace(/\\[,;:! ]/g,' ');
  for(let i=0;i<5;i++)s=s.replace(/\\[dt]?frac\s*\{([^{}]*)\}\s*\{([^{}]*)\}/g,(_,a,b)=>(/^[\w.]+$/.test(a)?a:'('+a+')')+'⁄'+(/^[\w.]+$/.test(b)?b:'('+b+')')).replace(/\\sqrt\s*\{([^{}]*)\}/g,'√($1)');
  s=esc(s.replace(/\\([A-Za-z]+)/g,(m,n)=>TEX[n]!==undefined?TEX[n]:n).replace(/\\([{}%$#&_])/g,(_,c)=>c==='{'?'\u0002':c==='}'?'\u0003':c).trim());
  s=s.replace(/\^\{([^{}]*)\}|\^(\S)/g,(_,a,b)=>'<sup>'+(a??b)+'</sup>').replace(/_\{([^{}]*)\}|_(\w)/g,(_,a,b)=>'<sub>'+(a??b)+'</sub>').replace(/[{}]/g,'').replace(/\u0002/g,'{').replace(/\u0003/g,'}');
  return '<span class="math'+(big?' big':'')+'">'+s.replace(/\n/g,'<br>')+'</span>';
}
function inline(s){
  const keep=[],put=x=>'\u0001'+(keep.push(x)-1)+'\u0001';
  const link=(url,html)=>'<a href="'+esc(url)+'" target="_blank" rel="noopener noreferrer">'+html+'</a>';
  s=s.replace(/(`+)([^\n]*?[^`\n])\1(?!`)/g,(_,q,c)=>put('<code>'+esc(c.trim()||c)+'</code>'))
    .replace(/\\\(([^\n]+?)\\\)/g,(_,m)=>put(math(m))).replace(/\$\$([^\n]+?)\$\$/g,(_,m)=>put(math(m))).replace(/(^|[^\\$\w])\$(?=\S)([^$\n]*?\S)\$(?![\d\w])/g,(_,b,m)=>b+put(math(m)))
    .replace(/\\([\\`*_{}\[\]()#+.!|~>$-])/g,(_,c)=>put(esc(c)))
    .replace(/!?\[([^\]\n]*)\]\((https?:\/\/(?:[^\s()]|\([^\s()]*\))+)(?:\s+"[^"\n]*")?\)/g,(_,t,u)=>put(link(u,t?inline(t):esc(u))))
    .replace(/<(https?:\/\/[^\s>]+)>/g,(_,u)=>put(link(u,esc(u))))
    .replace(/https?:\/\/[^\s<>"'\u0001]+/g,u=>{const end=(u.match(/[.,;:!?)\]*]+$/)||[''])[0];const v=end?u.slice(0,-end.length):u;return put(link(v,esc(v)))+end});
  s=esc(s).replace(/&#60;br\s*\/?&#62;/gi,'<br>')
    .replace(/\*\*\*(?=\S)(.+?)(?<=\S)\*\*\*/g,'<b><em>$1</em></b>').replace(/\*\*(?=\S)(.+?)(?<=\S)\*\*/g,'<b>$1</b>').replace(/(^|\W)__(?=\S)(.+?)(?<=\S)__(?!\w)/g,'$1<b>$2</b>')
    .replace(/\*(?=[^\s*])([^*]*?[^\s*])\*/g,'<em>$1</em>').replace(/(^|[^\w&])_(?=\S)([^_]*?\S)_(?!\w)/g,'$1<em>$2</em>').replace(/~~(?=\S)(.+?)~~/g,'<s>$1</s>');
  for(let i=0;i<4&&s.includes('\u0001');i++)s=s.replace(/\u0001(\d+)\u0001/g,(_,n)=>keep[n]||'');
  return s;
}
const WORDS=/\b(?:abstract|and|as|async|await|break|case|catch|class|const|continue|def|default|del|do|elif|else|enum|export|extends|false|False|final|finally|fn|for|from|func|function|global|if|impl|import|in|interface|is|lambda|let|match|mod|mut|namespace|new|nil|None|not|null|or|package|pass|private|protected|pub|public|raise|return|select|self|Self|static|struct|super|switch|this|throw|trait|true|True|try|type|typeof|undefined|union|unsafe|use|using|var|void|where|while|with|yield|int|str|bool|float|double|char|string|SELECT|FROM|WHERE|INSERT|UPDATE|DELETE|JOIN|ORDER|GROUP|BY|CREATE|TABLE|echo|then|fi|done|esac)\b/;
function paint(code,lang){
  if(code.length>40000||/^(text|txt|plain|md|markdown|)$/i.test(lang))return esc(code);
  const hash=/^(py|python|sh|bash|shell|zsh|yaml|yml|toml|ruby|rb|perl|r|dockerfile|makefile|powershell|ps1|ini|nim)$/i.test(lang),dash=/^(sql|lua|haskell|hs|ada)$/i.test(lang),mark=/^(html|xml|svg|vue)$/i.test(lang);
  const com=mark?'<!--[\\s\\S]*?(?:-->|$)':(hash?'#[^\\n]*|"""[\\s\\S]*?(?:"""|$)':dash?'--[^\\n]*':'\\/\\/[^\\n]*')+'|\\/\\*[\\s\\S]*?(?:\\*\\/|$)';
  const re=new RegExp('('+com+')|("(?:\\\\.|[^"\\\\\\n])*"?|\'(?:\\\\.|[^\'\\\\\\n])*\'|`(?:\\\\.|[^`\\\\])*`?)|(\\b(?:0x[\\da-fA-F_]+|\\d[\\d_]*(?:\\.\\d+)?(?:e[+-]?\\d+)?)\\b)|('+(mark?'<\\/?[\\w:-]+|\\/?>':WORDS.source)+')','g');
  let out='',at=0,m;
  while((m=re.exec(code))){if(!m[0]){re.lastIndex++;continue}out+=esc(code.slice(at,m.index))+'<span class="'+(m[1]?'c':m[2]?'s':m[3]?'n':'k')+'">'+esc(m[0])+'</span>';at=m.index+m[0].length}
  return out+esc(code.slice(at));
}
const block=(code,lang)=>'<div class="pre"><div><span>'+esc(lang||'code')+'</span><button type="button" data-copy>'+svg('copy')+'<span>Copy</span></button></div><pre><code>'+paint(code,lang||'')+'</code></pre></div>';
const cells=l=>{const out=[''];let tick=false;l=l.trim().replace(/^\|/,'').replace(/(^|[^\\])\|$/,'$1');for(let i=0;i<l.length;i++){const c=l[i];if(c==='\\'&&l[i+1]==='|'){out[out.length-1]+='|';i++}else if(c==='|'&&!tick)out.push('');else{if(c==='`')tick=!tick;out[out.length-1]+=c}}return out.map(x=>x.trim())};
const LI=/^(\s*)(?:([-*+•])|(\d{1,9})[.)])\s+(.*)$/;
// → the HTML of each top-level block (while a reply is written, only the blocks that changed are drawn again)
function md(src){
  const L=src.replace(/[\u0001-\u0003]/g,'').replace(/\r/g,'').replace(/\t/g,'    ').split('\n'),out=[];let i=0,para=[];
  const flush=()=>{if(para.length){out.push('<p>'+inline(para.join('\n')).replace(/\n/g,'<br>')+'</p>');para=[]}};
  while(i<L.length){
    const l=L[i];let m;
    if(m=l.match(/^(\s*)(`{3,}|~{3,})\s*([^\s`]*)[^`]*$/)){
      flush();const pad=m[1].length,code=[],end=new RegExp('^\\s*'+m[2][0]+'{'+m[2].length+',}\\s*$');i++;
      while(i<L.length&&!end.test(L[i]))code.push(L[i].slice(Math.min(pad,L[i].search(/\S|$/)))),i++;
      i++;out.push(block(code.join('\n'),m[3]));continue;
    }
    if(!l.trim()){flush();i++;continue}
    if(m=l.match(/^\s*(\$\$|\\\[)(.*)$/)){
      const end=m[1]==='$$'?'$$':'\\]';let body=m[2],j=i;
      while(!body.includes(end)&&j+1<L.length&&j-i<40)body+='\n'+L[++j];
      if(body.includes(end)){flush();out.push(math(body.slice(0,body.indexOf(end)),true));i=j+1;continue}
    }
    if(m=l.match(/^\s{0,3}(#{1,6})\s+(.*?)\s*#*$/)){flush();const n=Math.min(m[1].length,4);out.push('<h'+n+'>'+inline(m[2])+'</h'+n+'>');i++;continue}
    if(/^\s{0,3}([-*_])(\s*\1){2,}\s*$/.test(l)){flush();out.push('<hr>');i++;continue}
    if(/^\s{0,3}>/.test(l)){flush();const q=[];while(i<L.length&&/^\s{0,3}>/.test(L[i]))q.push(L[i++].replace(/^\s{0,3}>\s?/,''));out.push('<blockquote class="md">'+md(q.join('\n')).join('')+'</blockquote>');continue}
    if(l.includes('|')&&i+1<L.length&&/^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/.test(L[i+1])&&L[i+1].includes('-')&&cells(l).length===cells(L[i+1]).length){
      flush();const head=cells(l);i+=2;let t='<div class="table"><table><thead><tr>'+head.map(c=>'<th>'+inline(c)+'</th>').join('')+'</tr></thead><tbody>';
      while(i<L.length&&L[i].includes('|')&&L[i].trim()){const c=cells(L[i++]);t+='<tr>'+head.map((_,n)=>'<td>'+inline(c[n]||'')+'</td>').join('')+'</tr>'}
      out.push(t+'</tbody></table></div>');continue;
    }
    if(LI.test(l)){flush();const r=list(L,i);out.push(r[0]);i=r[1];continue}
    para.push(l);i++;
  }
  flush();return out;
}
function list(L,i){
  const f=L[i].match(LI),base=f[1].length,num=f[3]!==undefined,items=[];
  while(i<L.length){
    const m=L[i].match(LI);
    if(!m||m[1].length>base+1||m[1].length<base-1||(m[3]!==undefined)!==num)break;
    const body=[m[4]],inner=L[i].length-m[4].length;i++;
    while(i<L.length){
      const ind=L[i].search(/\S|$/),n=L[i].match(LI);
      if(!L[i].trim()){let j=i+1;while(j<L.length&&!L[j].trim())j++;if(j<L.length&&L[j].search(/\S/)>base+1){body.push('');i++;continue}break}
      if(n&&ind<=base+1)break;
      if(!n&&ind<=base&&(/^\s*(#{1,6}\s|>|```|~~~|\|)/.test(L[i])||body[body.length-1]===''))break;
      body.push(L[i].slice(Math.min(ind,inner)));i++;
    }
    let task='';const t=body[0].match(/^\[([ xX])\]\s+(.*)/);if(t){body[0]=t[2];task='<input type="checkbox" disabled'+(t[1]===' '?'':' checked')+'>'}
    const parts=md(body.join('\n')),loose=body.includes('')&&parts.length>1;
    if(!loose&&parts[0]&&parts[0].startsWith('<p>'))parts[0]=parts[0].slice(3,-4);
    items.push('<li'+(task?' class="task"':'')+'>'+task+parts.join('')+'</li>');
    let j=i;while(j<L.length&&!L[j].trim())j++;const n=j<L.length&&L[j].match(LI);if(n&&Math.abs(n[1].length-base)<2&&(n[3]!==undefined)===num)i=j;
  }
  return [(num?'<ol start="'+f[3]+'">':'<ul>')+items.join('')+(num?'</ol>':'</ul>'),i];
}
function writeMd(el,src){
  const now=md(src),was=el._blocks||[];
  now.forEach((b,i)=>{if(was[i]===b)return;const t=document.createElement('template');t.innerHTML=b;const n=t.content.firstChild;if(el.children[i])el.children[i].replaceWith(n);else el.append(n)});
  while(el.children.length>now.length)el.lastChild.remove();
  el._blocks=now;el._src=src;
}
document.addEventListener('click',async e=>{
  const b=e.target.closest('[data-copy]');if(!b)return;
  await copy(b.closest('.pre').querySelector('code').textContent);b.innerHTML=svg('check')+'<span>Copied</span>';setTimeout(()=>b.innerHTML=svg('copy')+'<span>Copy</span>',1400);
});

// ---------- the conversation
const TOOLS={read_file:'Read a file',list_files:'Looked at the folder',grep:'Searched the files',search_project:'Searched the files',outline:'Looked at the code',find_symbol:'Looked up a name',compare:'Compared files',git:'Used git',web_search:'Searched the web',fetch_url:'Opened a page',run_command:'Ran a command',edit_file:'Edited a file',write_file:'Wrote a file',audit_code:'Checked the code',generate_image:'Made a picture',calculate:'Calculated',current_datetime:'Checked the time'};
const DOING={read_file:'Reading a file',list_files:'Looking at the folder',grep:'Searching the files',search_project:'Searching the files',web_search:'Searching the web',fetch_url:'Opening a page',run_command:'Running a command',edit_file:'Editing a file',write_file:'Writing a file',audit_code:'Checking the code',generate_image:'Making a picture'};
const tool=n=>TOOLS[n]||'Used '+String(n||'a tool').replace(/^mcp__(.+?)__/,'$1: ').replace(/_/g,' ');
const took=s=>s<60?s+'s':Math.floor(s/60)+'m '+String(s%60).padStart(2,'0')+'s';
const blob=f=>{if(!pics.has(f))pics.set(f,call('images/'+encodeURIComponent(f)).then(r=>r.blob()).then(b=>({url:URL.createObjectURL(b),blob:b})).catch(()=>{pics.delete(f);return null}));return pics.get(f)};
function pictures(list,x){
  const box=h('div.pics'+(list.length===1?'.one':''));
  list.forEach((im,n)=>{
    const img=h('img',{alt:im.prompt||im.name||'Picture'});
    const b=h('button.pic',{type:'button',aria:{label:'Open the picture'},onclick:()=>view(list,n,x.model)},img);
    if(im.width&&im.height){b.style.aspectRatio=im.width+'/'+im.height;if(list.length===1)b.style.maxWidth='min(100%,'+Math.round(Math.min(560,innerHeight*.62*im.width/im.height))+'px)'}
    img.onload=()=>{img.classList.add('ok');follow()};
    blob(im.file).then(p=>{if(p)img.src=p.url;else b.replaceWith(h('div.none',null,'This picture could not be loaded'))});
    box.append(b);
  });
  return box;
}
const promptText=(im,model)=>[im.prompt,im.negative&&'Negative prompt: '+im.negative,[im.seed!=null&&'Seed: '+im.seed,im.width&&'Size: '+im.width+'x'+im.height,model&&'Model: '+model].filter(Boolean).join(', ')].filter(Boolean).join('\n');
function build(x){
  if(x.k==='text'){const b=h('div.md');writeMd(b,x.text);const e=h('div.it.text',null,b,x.live?null:h('div.acts',null,copier('Copy the answer',()=>b._src),ib('again','Answer again',()=>again())));e._md=b;return e}
  if(x.k==='user'||x.k==='wait')return h('div.it.user'+(x.k==='wait'?'.wait':''),null,
    x.images&&x.images.length?pictures(x.images,x):null,
    x.files&&x.files.length?h('div.chips',null,...x.files.map(f=>h('span.file',null,ic('file'),h('span',null,f.name)))):null,
    x.text?h('div.bub',null,x.text):null,
    x.id?h('div.acts',null,copier('Copy the message',x.text),ib('edit','Edit and send again',e=>edit(e.currentTarget.closest('.it'),x))):null);
  if(x.k==='images'){const one=x.images.length===1;return h('div.it',null,pictures(x.images,x),h('div.acts',null,x.images[0]&&x.images[0].prompt?copier('Copy the prompt'+(one?'':'s'),x.images.map(i=>promptText(i,x.model)).join('\n\n')):null,ib('save',one?'Save the picture':'Save the pictures',()=>x.images.forEach((i,n)=>setTimeout(()=>savePic(i),n*300)))))}
  if(x.k==='error')return h('div.it.err',{},h('b',null,x.unsent?'Your message was not sent':'The reply stopped'),x.text+'\n',x.unsent?null:h('button.plain',{type:'button',onclick:()=>again()},ic('again'),'Try again'));
  if(x.k==='note')return h('div.it.note',null,x.text);
  if(x.k==='research'){const run=x.state==='running',pc=Math.round((x.progress||0)*100);return h('div.it.work'+(run?'.now':''),null,run?h('span.pulse'):ic('telescope'),run?(x.step||'Researching')+' · '+pc+'%':x.state==='done'?'Researched'+(x.sources?' · '+x.sources+(x.sources===1?' source':' sources'):''):'The research stopped',run?bar(pc/100):null)}
  if(x.k==='now'){const t=h('time');const e=h('div.it.work.now',{},h('span.pulse'),h('span',null,x.text),t,x.frac!=null?bar(x.frac):null);e._time=t;return e}
  if(x.k==='ask'){
    const say=(text,decision,cls)=>h('button.'+cls,{type:'button',onclick:async e=>{const all=e.currentTarget.parentNode.querySelectorAll('button');all.forEach(b=>b.disabled=true);try{await post('chats/'+open+'/confirm',{ask:x.id,decision})}catch(err){oops(err);all.forEach(b=>b.disabled=false)}}},text);
    return h('div.it.ask',{role:'group',aria:{label:x.text}},h('b',null,x.text),h('pre',null,x.command),x.folder?h('small',null,'in the folder '+x.folder):null,h('div.row',null,say('Allow once','allow','primary'),say('Always in this chat','always','plain'),say('Deny','deny','plain')));
  }
  // steps: one quiet line, the list on demand
  const n=x.tools.length,label=[x.secs?'Thought for '+took(x.secs):n?'':'Thought about it',n===1?tool(x.tools[0]):n?n+' steps':''].filter(Boolean).join(' · ');
  if(n<2)return h('div.it.work',null,ic(n?'check':'brain'),label);
  const groups=[];for(const t of x.tools){const g=groups[groups.length-1];if(g&&g[0]===t)g[1]++;else groups.push([t,1])}
  return h('div.it.work',null,h('details',null,h('summary',null,ic('check'),label,ic('down')),h('ul',null,...groups.map(([t,c])=>h('li',null,tool(t)+(c>1?' × '+c:''))))));
}
function bar(f){const s=h('span');s.style.width=Math.round(f*100)+'%';return h('div.bar',null,s)}
let shown=[],busyFrom=0;
function draw(){
  if(!chat)return;
  const all=chat.items.slice(),l=live||{},busy=l.busy??chat.busy;
  const said=chat.items.filter(x=>x.k==='text').pop(),stored=!!(l.text&&said&&said.text.trim().startsWith(l.text.trim())&&chat.items.lastIndexOf(said)>chat.items.map(x=>x.k).lastIndexOf('user'));
  if(chat.sent)all.push(...chat.sent);
  if((busy||l.held)&&l.text&&!stored)all.push({k:'text',text:l.text,live:true});
  const researching=all.some(x=>x.k==='research'&&x.state==='running');
  if(busy&&l.ask)all.push({k:'ask',...l.ask});
  else if(busy&&!researching&&(!l.text||stored||l.tool)){
    const t=l.tool;all.push({k:'now',text:t?(t.label||DOING[t.name]||tool(t.name).replace(/^Used /,'Using ')):l.loading?'Loading the model':l.thinking?'Thinking':'Working',frac:t?t.frac:null});
  }
  for(const q of chat.queued)all.push({k:'wait',text:q});
  const box=$('items'),was=shown;shown=all.map(x=>[x.k,JSON.stringify(x)]);
  all.forEach((x,i)=>{
    const e=box.children[i];
    if(was[i]&&e&&was[i][1]===shown[i][1])return;
    // text that grows keeps its element, so a selection and the scroll position survive
    if(e&&was[i]&&was[i][0]==='text'&&x.k==='text'&&e._md){if(e._md._src!==x.text)writeMd(e._md,x.text);if(!x.live&&!e.querySelector(':scope>.acts'))e.append(build(x).lastChild);return}
    if(e&&e.classList.contains('editing'))return;
    const n=build(x);if(was.length&&i>=was.length)n.classList.add('in');
    if(e)e.replaceWith(n);else box.append(n);
  });
  while(box.children.length>all.length)box.lastChild.remove();
  [...box.children].forEach((e,i)=>e.classList.toggle('last',!busy&&i===all.length-1));
  $('stop').hidden=!busy;$('send').hidden=busy&&!ready();
  if(busy&&!busyFrom)busyFrom=Date.now();if(!busy)busyFrom=0;
  clock();empty();follow();
}
function clock(){const e=$('items').lastElementChild,n=e&&(e._time||[...$('items').children].map(x=>x._time).find(Boolean));if(n&&busyFrom){const s=Math.floor((Date.now()-busyFrom)/1000);n.textContent=s>2?took(s):''}}
setInterval(clock,1000);
const empty=()=>$('main').classList.toggle('empty',!open||(!!chat&&!$('items').children.length));
const sc=$('scroll');
function follow(){if(near)sc.scrollTop=sc.scrollHeight;$('jump').hidden=near||!open||$('main').classList.contains('empty')}
let lastTop=0;
sc.addEventListener('scroll',()=>{const left=sc.scrollHeight-sc.scrollTop-sc.clientHeight;if(sc.scrollTop<lastTop-2&&left>30)near=false;else if(left<40)near=true;lastTop=sc.scrollTop;$('jump').hidden=near||left<200},{passive:true});
$('jump').onclick=()=>{near=true;sc.scrollTo({top:sc.scrollHeight,behavior:'smooth'})};
new ResizeObserver(()=>follow()).observe(sc);

let loading=false,againLoad=false;
async function load(){
  if(!open)return;if(loading){againLoad=true;return}
  loading=true;const id=open;
  try{
    const c=await get('chats/'+id);if(id!==open)return;
    // what was just sent stays on screen until the computer has it
    if(chat&&chat.sent&&!(c.items.filter(x=>x.k==='user').length>chat.sentAt||c.queued.length))c.sent=chat.sent,c.sentAt=chat.sentAt;
    chat=c;if(live&&live.held)live.text='',live.held=false;head();draw();
  }catch(e){if(e.name==='AbortError')return;if(e instanceof Lost)offline(true);else{oops(e);go(null)}}
  finally{loading=false;if(againLoad||id!==open){againLoad=false;setTimeout(load,60)}}
}
let ctl=null,retry=0,retryTimer=0,watch=0;
function stopLive(){if(ctl)ctl.abort();ctl=null;clearTimeout(retryTimer);clearTimeout(watch)}
async function stream(){
  stopLive();if(!open||document.hidden)return;
  const my=ctl=new AbortController(),id=open;let rev=null,buf='';live=null;
  // (the computer sends at least an empty line every 10 s; silence means the connection is gone)
  const alive=()=>{clearTimeout(watch);watch=setTimeout(()=>my.abort('quiet'),25000)};
  try{
    alive();const r=(await call('chats/'+id+'/live',undefined,my.signal)).body.getReader(),dec=new TextDecoder();
    for(;;){
      const {done,value}=await r.read();if(done)break;
      if(my!==ctl)return;
      alive();retry=0;offline(false);buf+=dec.decode(value,{stream:true});
      const lines=buf.split('\n');buf=lines.pop();let news=false;
      for(const l of lines){
        if(!l.trim())continue;const m=JSON.parse(l),prev=live,same=prev&&prev.reply===m.reply&&!m.start;
        live={...m,text:(same?prev.text:'')+(m.add||'')};news=true;
        // the reply is finished: its text stays until the stored message is here
        if(!m.reply&&prev&&prev.text){live.text=prev.text;live.held=true}
        if(m.rev!==rev){rev=m.rev;clearTimeout(stream.t);stream.t=setTimeout(load,40)}
      }
      if(news&&!stream.f)stream.f=requestAnimationFrame(()=>{stream.f=0;draw()});
    }
  }catch(e){if(my!==ctl)return;if(e instanceof Error&&!(e instanceof Lost)&&e.name!=='AbortError'&&!(e instanceof TypeError)){oops(e);if(/no longer exists/.test(e.message))return go(null)}}
  if(my!==ctl||!$('connect').hidden)return;
  if(retry++)offline(true);
  retryTimer=setTimeout(stream,Math.min(500*retry,4000));
}
function offline(v){$('offline').hidden=!v}
function head(){
  $('title').textContent=open?(chat?chat.title:''):'New chat';document.title=open&&chat?chat.title+' · Lumen':'Lumen';
  $('sub').textContent=open&&chat?[chat.project,chat.room&&chat.used?Math.min(100,Math.round(chat.used/chat.room*100))+'% of the context used':''].filter(Boolean).join(' · '):phone.matches?[S.model,S.status].filter(Boolean).join(' · '):'';
  $('more').hidden=$('new2').hidden=!open;
  const p=S.projects.find(p=>p.id===project);$('project').hidden=!!open||!S.projects.length;$('project').classList.toggle('set',!!p);$('project').lastElementChild.textContent=p?p.name:'Project';
}
function go(id,push=true){
  if(push&&(id||'')!==(hash().get('chat')||''))history.pushState(null,'',id?'#chat='+id:'/');
  drafts[open||'']=$('text').value;
  open=id;chat=null;live=null;shown=[];near=true;busyFrom=0;$('items').replaceChildren();$('text').value=drafts[id||'']||'';size();
  $('stop').hidden=true;$('send').hidden=false;document.body.classList.remove('drawer');
  head();empty();sidebar();stopLive();
  if(id){load();stream()}
  if(!touch.matches)$('text').focus();
}
const drafts={};
addEventListener('popstate',()=>go(hash().get('chat'),false));
document.addEventListener('visibilitychange',()=>{if(document.hidden)stopLive();else if($('connect').hidden){refresh();if(open){load();stream()}}});

// ---------- the list of chats
async function refresh(){
  clearTimeout(listTimer);
  try{S=await get('state');offline(false);sidebar();head();status()}
  catch(e){if(e.name==='AbortError')return;if(e instanceof Lost)offline(true)}
  if(!document.hidden&&$('connect').hidden)listTimer=setTimeout(refresh,5000);
}
function status(){$('model').textContent=S.model||'No model';$('status').textContent=S.status;$('led').className='led '+S.led}
function group(t){const d=new Date(t),n=new Date(),day=x=>new Date(x.getFullYear(),x.getMonth(),x.getDate()).getTime(),a=Math.round((day(n)-day(d))/864e5);return a<=0?'Today':a===1?'Yesterday':a<7?'Previous 7 days':a<30?'Previous 30 days':d.toLocaleDateString(undefined,{month:'long',year:d.getFullYear()===n.getFullYear()?undefined:'numeric'})}
let sideKey='';
function sidebar(){
  const q=$('find').value.trim().toLowerCase(),names=Object.fromEntries(S.projects.map(p=>[p.id,p.name]));
  const list=S.chats.filter(c=>!q||c.title.toLowerCase().includes(q)||(names[c.project]||'').toLowerCase().includes(q)||(hits&&hits.includes(c.id))).sort((a,b)=>b.pinned-a.pinned||b.updated-a.updated);
  const k=JSON.stringify([list,open,q,names,new Date().getDate()]);if(k===sideKey)return;sideKey=k;
  const box=$('chats'),top=box.scrollTop,out=[];let last='';
  for(const c of list){
    const g=c.pinned?'Pinned':group(c.updated);if(g!==last){out.push(h('h2',null,g));last=g}
    const row=h('div.chat'+(c.id===open?'.on':''),null,h('a',{href:'#chat='+c.id,title:c.title,onclick:e=>{if(e.ctrlKey||e.metaKey||e.shiftKey)return;e.preventDefault();go(c.id)}},h('span',null,c.title),c.asks?h('small.asks',null,'Needs your OK'):c.busy?h('span.dot',{title:'Answering'}):names[c.project]?h('small',null,names[c.project]):null),ib('more','Options for '+c.title,e=>chatMenu(e.currentTarget,c)));
    if(c.id===open)row.firstChild.setAttribute('aria-current','page');out.push(row);
  }
  if(!list.length)out.push(h('div.none',null,q?'No chat matches “'+$('find').value.trim()+'”':'Your chats will show up here'));
  box.replaceChildren(...out);box.scrollTop=top;
}
let findTimer;
$('find').oninput=()=>{hits=null;sidebar();clearTimeout(findTimer);const q=$('find').value.trim();if(q.length>1)findTimer=setTimeout(async()=>{try{const r=await post('search',{text:q});if($('find').value.trim()===q){hits=r.ids;sidebar()}}catch(e){oops(e)}},250)};

// ---------- menus and dialogs
const sheet=$('sheet');
sheet.addEventListener('click',e=>{if(e.target===sheet){const r=sheet.getBoundingClientRect();if(e.clientX<r.left||e.clientX>r.right||e.clientY<r.top||e.clientY>r.bottom)sheet.close()}});
function menu(at,title,items){
  sheet.className='';sheet.style.cssText='';
  sheet.replaceChildren(...(title?[h('h3',null,title)]:[]),...items.filter(Boolean).map(m=>h('button.mi'+(m.red?'.red':''),{type:'button',onclick:()=>{sheet.close();m.run()}},ic(m.icon),h('span.two',null,h('span',null,m.text),m.small?h('small',null,m.small):null),m.on?h('i.yes',{innerHTML:svg('check')}):null)));
  sheet.showModal();
  if(!phone.matches){const r=at.getBoundingClientRect(),w=sheet.offsetWidth,t=sheet.offsetHeight;sheet.style.left=Math.max(8,Math.min(r.left,innerWidth-w-8))+'px';sheet.style.top=(r.bottom+t+10<innerHeight?r.bottom+6:Math.max(8,r.top-t-6))+'px'}
}
function ask(title,text,yes,{value,red}={}){
  return new Promise(res=>{
    const input=value!==undefined?h('input',{value,maxLength:120,aria:{label:title}}):null;let ok=null;
    const f=h('form',{onsubmit:e=>{e.preventDefault();ok=input?input.value.trim():true;sheet.close()}},h('h2',null,title),text?h('p',null,text):null,input,h('div.row',null,h('button.plain',{type:'button',onclick:()=>sheet.close()},'Cancel'),h('button.primary'+(red?'.bad':''),null,yes)));
    sheet.className='box';sheet.style.cssText='';sheet.replaceChildren(f);sheet.showModal();if(input)input.select();
    sheet.addEventListener('close',()=>res(ok),{once:true});
  });
}
function chatMenu(at,c){menu(at,phone.matches?c.title:'',[
  {icon:'edit',text:'Rename',run:async()=>{const t=await ask('Rename chat','','Rename',{value:c.title});if(t)act(c.id+'/rename',{title:t})}},
  {icon:'pin',text:c.pinned?'Unpin':'Pin to the top',run:()=>act(c.id+'/pin',{pinned:!c.pinned})},
  {icon:'trash',text:'Delete',red:true,run:async()=>{if(await ask('Delete this chat?','“'+c.title+'” is deleted from the computer too. This can’t be undone.','Delete',{red:true})){await act(c.id+'/delete');if(open===c.id)go(null)}}}])}
async function act(path,body){try{await post('chats/'+path,body);await refresh();if(open)load()}catch(e){oops(e)}}
$('more').onclick=e=>{const c=S.chats.find(c=>c.id===open)||(chat&&{id:open,title:chat.title,pinned:chat.pinned});if(c)chatMenu(e.currentTarget,c)};
const size1=b=>b>1e9?(b/1e9).toFixed(1)+' GB':Math.round(b/1e6)+' MB';
$('engine').onclick=e=>S.models.length?menu(e.currentTarget,'Model on the computer',S.models.map(m=>({icon:'cube',text:m.file.replace(/\.gguf$/i,''),small:size1(m.size)+(m.vision?' · sees pictures':''),on:m.active,run:async()=>{if(m.active)return;try{await post('model',{file:m.file});toast('Loading '+m.file.replace(/\.gguf$/i,'')+'…');refresh()}catch(e){oops(e)}}}))):toast('No model is installed yet. Download one in Lumen on the computer.');
$('project').onclick=e=>menu(e.currentTarget,'Start in a project',[{icon:'x',text:'No project',on:!project,run:()=>{project=null;head()}},...S.projects.map(p=>({icon:'folder',text:p.name,on:p.id===project,run:()=>{project=p.id;head()}}))]);

// ---------- writing
const on=id=>$(id).getAttribute('aria-pressed')==='true';
for(const id of ['think','web','research'])$(id).onclick=()=>{$(id).setAttribute('aria-pressed',!on(id));$(id).title='';if(id==='think')store.set('lumen-think',on('think'))};
const ready=()=>!!($('text').value.trim()||files.length);
function size(){const t=$('text');t.style.height='41px';t.style.height=t.scrollHeight+'px';t.style.overflowY=t.scrollHeight>t.clientHeight+2?'auto':'hidden';const busy=!$('stop').hidden;$('send').disabled=!ready();$('send').hidden=busy&&!ready();follow()}
$('text').oninput=size;
$('text').onkeydown=e=>{if(e.key==='Enter'&&!e.shiftKey&&!e.isComposing&&!touch.matches){e.preventDefault();$('composer').requestSubmit()}};
let sending=false;
$('composer').onsubmit=async e=>{
  e.preventDefault();if(!ready()||sending)return;
  if(files.some(f=>!f.data))return toast('Still reading a file, one moment');
  sending=true;$('send').disabled=true;
  const text=$('text').value.trim(),sent=files,from=open;
  try{
    let id=open;if(!id)id=(await post('chats',{project})).id;
    await post('chats/'+id+'/send',{text,think:on('think'),web:on('web'),research:on('research'),files:sent.map(f=>({name:f.name,data:f.data}))});
    files=[];chips();$('text').value='';$('research').setAttribute('aria-pressed',false);
    if(open===from&&open!==id){drafts['']='';go(id)}
    if(open===id){near=true;chat=chat||{items:[],queued:[],title:'',busy:true};if(!(live&&live.busy)){chat.sent=[{k:'user',text,images:[],files:sent.map(f=>({name:f.name}))}];chat.sentAt=chat.items.filter(x=>x.k==='user').length;chat.busy=true}draw();setTimeout(load,120)}
    refresh();
  }catch(e){oops(e)}
  sending=false;size();
};
$('stop').onclick=async()=>{try{await post('chats/'+open+'/stop')}catch(e){oops(e)}};
async function again(message,text){try{near=true;await post('chats/'+open+'/again',{message,text,think:on('think'),web:on('web')});load();return true}catch(e){oops(e)}}
function edit(e,x){
  const t=h('textarea',{value:x.text,aria:{label:'Edit the message'}}),fit=()=>{t.style.height='auto';t.style.height=t.scrollHeight+'px'};
  const back=()=>{e.classList.remove('editing');e.replaceWith(build(x))};
  const f=h('form.edit',{onsubmit:async ev=>{ev.preventDefault();if(t.value.trim()&&await again(x.id,t.value.trim()))e.classList.remove('editing')}},t,h('div',null,h('button.plain',{type:'button',onclick:back},'Cancel'),h('button.primary',null,'Send')));
  t.oninput=fit;t.onkeydown=ev=>{if(ev.key==='Escape')back();if(ev.key==='Enter'&&!ev.shiftKey&&!ev.isComposing&&!touch.matches){ev.preventDefault();f.requestSubmit()}};
  e.classList.add('editing');e.replaceChildren(f);fit();t.focus();
}
// pictures are made smaller here: quicker to send, and what the model can use (also turns an iPhone's HEIC into JPEG)
async function shrink(file){
  const url=URL.createObjectURL(file);
  try{const i=new Image();i.src=url;await i.decode();const k=Math.min(1,2048/Math.max(i.naturalWidth,i.naturalHeight)),c=h('canvas',{width:Math.round(i.naturalWidth*k),height:Math.round(i.naturalHeight*k)}),g=c.getContext('2d');g.fillStyle='#fff';g.fillRect(0,0,c.width,c.height);g.drawImage(i,0,0,c.width,c.height);return c.toDataURL('image/jpeg',.9)}
  finally{URL.revokeObjectURL(url)}
}
const read=f=>new Promise((ok,no)=>{const r=new FileReader();r.onload=()=>ok(r.result);r.onerror=no;r.readAsDataURL(f)});
async function add(list){
  for(const f of [...list]){
    if(files.length>=10){toast('At most 10 files in one message');break}
    const image=f.type.startsWith('image/')||/\.(heic|heif)$/i.test(f.name);
    if(image&&!S.vision){toast('The model on the computer can’t see pictures. Pick one that can, or add image support on Lumen’s Models page.');continue}
    if(!image&&f.size>15e6){toast(f.name+' is too big (at most 15 MB)');continue}
    const it={name:f.name||'picture.jpg',image};files.push(it);chips();
    try{it.data=image?await shrink(f):(await read(f)).replace(/^data:[^,]*,/,'data:application/octet-stream;base64,')}
    catch(e){files=files.filter(x=>x!==it);toast(it.name+' could not be read')}
    chips();
  }
}
function chips(){
  $('files').hidden=!files.length;
  $('files').replaceChildren(...files.map(f=>h('div',null,f.image&&f.data?h('img',{src:f.data,alt:f.name}):h('span.file',null,f.data?ic('file'):h('span.spin'),h('span',null,f.name)),ib('x','Remove '+f.name,()=>{files=files.filter(x=>x!==f);chips()}))));size();
}
$('attach').onclick=()=>$('pick').click();
$('pick').onchange=()=>{add($('pick').files);$('pick').value=''};
$('text').onpaste=e=>{const f=[...e.clipboardData.files];if(f.length){e.preventDefault();add(f)}};
addEventListener('dragover',e=>{if([...e.dataTransfer.types].includes('Files')){e.preventDefault();$('composer').classList.add('drop')}});
addEventListener('dragleave',e=>{if(!e.relatedTarget)$('composer').classList.remove('drop')});
addEventListener('drop',e=>{$('composer').classList.remove('drop');if(e.dataTransfer.files.length){e.preventDefault();add(e.dataTransfer.files)}});

// ---------- one picture, large
async function savePic(im){
  const p=await blob(im.file);if(!p)return toast('This picture could not be loaded');
  const name=(im.name||'picture').replace(/\.\w+$/,'')+'.'+(im.file.split('.').pop()||'png'),f=new File([p.blob],name,{type:p.blob.type});
  if(touch.matches&&navigator.canShare&&navigator.canShare({files:[f]})){try{await navigator.share({files:[f]});return}catch(e){if(e.name==='AbortError')return}}
  h('a',{href:p.url,download:name}).click();
}
const viewer=$('viewer');
function view(list,n,model){
  const im=list[n],img=h('img',{alt:im.prompt||im.name||'Picture'});blob(im.file).then(p=>p&&(img.src=p.url));
  const step=d=>{if(list[n+d])view(list,n+d,model)};let x0=null;
  const stage=h('div.stage',{onclick:e=>{if(e.target===stage)viewer.close()},ontouchstart:e=>x0=e.touches.length===1?e.touches[0].clientX:null,ontouchend:e=>{const zoom=window.visualViewport&&visualViewport.scale>1.05;if(x0!==null&&!zoom){const d=e.changedTouches[0].clientX-x0;if(Math.abs(d)>50)step(d<0?1:-1)}x0=null}},img);
  if(n>0){const b=ib('down','Previous picture',()=>step(-1));b.classList.add('nav','prev');stage.append(b)}
  if(n<list.length-1){const b=ib('down','Next picture',()=>step(1));b.classList.add('nav','next');stage.append(b)}
  const part=(t,v)=>v?[h('h4',null,t,copier('Copy: '+t.toLowerCase(),v)),h('p',null,v)]:[];
  const info=[im.width&&im.width+' × '+im.height,im.seed!=null&&'seed '+im.seed,model].filter(Boolean).join(' · ');
  viewer.replaceChildren(h('div.top',null,h('span',null,(list.length>1?(n+1)+' of '+list.length+(info?' · ':''):'')+info),ib('save','Save the picture',()=>savePic(im)),ib('x','Close',()=>viewer.close())),stage,...(im.prompt?[h('div.info',null,...part('Prompt',im.prompt),...part('Negative prompt',im.negative))]:[]));
  viewer.onkeydown=e=>{if(e.key==='ArrowRight')step(1);if(e.key==='ArrowLeft')step(-1)};
  if(!viewer.open)viewer.showModal();
}

// ---------- the frame
$('new').onclick=$('new2').onclick=()=>go(null);
$('menu').onclick=()=>phone.matches?document.body.classList.add('drawer'):shut(false);
$('hide').onclick=()=>phone.matches?document.body.classList.remove('drawer'):shut(true);
$('scrim').onclick=()=>document.body.classList.remove('drawer');
const shut=v=>{document.body.classList.toggle('shut',v);store.set('lumen-shut',v?'1':'')};
shut(!!store.get('lumen-shut'));
addEventListener('keydown',e=>{
  if(document.querySelector('dialog[open]'))return;
  if(e.key==='Escape')document.body.classList.remove('drawer');
  if((e.ctrlKey||e.metaKey)&&e.key.toLowerCase()==='k'){e.preventDefault();phone.matches?document.body.classList.add('drawer'):shut(false);$('find').focus()}
});
// a swipe from the left edge opens the list, one to the left closes it
let sx=null,sy=0;
addEventListener('touchstart',e=>{const t=e.touches[0],d=document.body.classList.contains('drawer');sx=e.touches.length===1&&phone.matches&&!document.querySelector('dialog[open]')&&(d||t.clientX<28&&t.clientX>0)?t.clientX:null;sy=t.clientY},{passive:true});
addEventListener('touchend',e=>{if(sx===null)return;const t=e.changedTouches[0],dx=t.clientX-sx;if(Math.abs(dx)>50&&Math.abs(dx)>Math.abs(t.clientY-sy)*1.3)document.body.classList.toggle('drawer',dx>0);sx=null},{passive:true});
// iPhones lay the keyboard over the page: keep the composer above it
if(window.visualViewport){const v=visualViewport,fit=()=>{if(v.scale>1.01)return;const kb=innerHeight-v.height>120;document.body.classList.toggle('kb',kb||(touch.matches&&document.activeElement===$('text')));$('app').style.setProperty('--h',v.height+'px');if(kb)scrollTo(0,0);follow()};v.addEventListener('resize',fit);v.addEventListener('scroll',fit);fit()}
async function start(){
  $('connect').hidden=true;$('app').hidden=false;head();empty();
  await refresh();
  if(!$('connect').hidden)return;
  $('think').setAttribute('aria-pressed',store.get('lumen-think')?store.get('lumen-think')==='true':S.thinking!==false);
  go(hash().get('chat'),false);
}
if(key)start();else connect();
