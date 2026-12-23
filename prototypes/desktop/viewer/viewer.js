// Small stand-in for the Claude Design runtime, so the prototype runs in any browser.
(()=>{const E=React.createElement;class DCLogic extends React.Component{render(){return this.constructor.__tpl(this.renderVals())}}
const cache={};
const camel=s=>s.replace(/-([a-z])/g,(_,c)=>c.toUpperCase());
const val=(p,v)=>{p=p.trim();if(p==='true')return true;if(p==='false')return false;return p.split('.').reduce((o,k)=>o==null?undefined:o[k],v)};
const hole=(s,v)=>{const m=/^\{\{([^}]+)\}\}$/.exec(s.trim());if(m)return val(m[1],v);return s.replace(/\{\{([^}]+)\}\}/g,(_,p)=>{const x=val(p,v);return x==null?'':x})};
const css=s=>{const o={};s.split(/;(?![^(]*\))/).forEach(d=>{const i=d.indexOf(':');if(i<0)return;const k=d.slice(0,i).trim();o[k.startsWith('--')?k:camel(k.replace(/^-/,''))]=d.slice(i+1).trim()});return o};
const comp=n=>{ if(n.nodeType===3){const t=n.nodeValue;if(!t.trim()&&/\n/.test(t))return()=>null;return v=>/\{\{/.test(t)?t.split(/(\{\{[^}]+\}\})/).map(x=>hole(x,v)).map(x=>typeof x==='boolean'?null:x).join(''):t}
 if(n.nodeType!==1)return()=>null;const kids=[...n.childNodes].map(comp),ch=v=>kids.map(k=>k(v)),at=[...n.attributes];const T=n.localName;
 if(T==='helmet')return()=>null;
 if(T==='sc-if')return v=>hole(n.getAttribute('value'),v)?E(React.Fragment,null,...ch(v)):null;
 if(T==='sc-for'){const as=n.getAttribute('as');return v=>(hole(n.getAttribute('list'),v)||[]).map((x,i)=>E(React.Fragment,{key:i},...ch({...v,[as]:x,$index:i})))}
 if(T==='dc-import'){const nm=n.getAttribute('name');return v=>{const p={};at.forEach(a=>{if(!/^(name|hint-)/.test(a.name))p[camel(a.name)]=hole(a.value,v)});return cache[nm]?E(cache[nm],p):null}}
 return v=>{const p={};at.forEach(a=>{let k=a.name,x=hole(a.value,v);if(k==='xmlns')return;if(k==='style')x=css(String(x));if(k==='class')k='className';else if(k==='for')k='htmlFor';else if(k==='tabindex')k='tabIndex';else if(k==='autocomplete')k='autoComplete';else if(k==='spellcheck')k='spellCheck';else if(!/^(data|aria)-/.test(k))k=camel(k);p[k]=x});return E(T,p,...ch(v))}};
window.load=async nm=>{let h=window.NEXUS_FILES[nm];let t=h.slice(h.indexOf('<x-dc>'),h.indexOf('</x-dc>')+7).replace(/<helmet>[\s\S]*?<\/helmet>/,'').replace(/<(input|br|img)\b((?:"[^"]*"|[^>"])*)>/g,'<$1$2/>');
 const d=new DOMParser().parseFromString('<r xmlns="http://www.w3.org/1999/xhtml">'+t+'</r>','application/xhtml+xml');if(d.querySelector('parsererror'))throw new Error(nm+d.querySelector('parsererror').textContent.slice(0,300));
 const js=h.match(/data-dc-script[^>]*>\n([\s\S]*?)<\/script>/)[1];const C=new Function('DCLogic',js+';return Component')(DCLogic);const f=[...d.querySelector('x-dc').childNodes].map(comp);C.__tpl=v=>E(React.Fragment,null,...f.map(k=>k(v)));cache[nm]=C;return C};
(async()=>{const q=new URLSearchParams(location.search).get('c')||'Main';for(const n of['Files','Settings','Calculator','Terminal','Editor','Photos','Music','Calendar','Monitor','Weather','Main'])await load(n);
 ReactDOM.createRoot(document.getElementById('root')).render(E(cache[q],{ref:c=>window.app=c}))})()})();
