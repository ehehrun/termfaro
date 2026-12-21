'use strict';
window.addEventListener('error',()=>Termfaro.failed());
window.addEventListener('unhandledrejection',()=>Termfaro.failed());
const terminal = new Terminal({fontSize:14,fontFamily:'monospace',scrollback:2000,allowProposedApi:true,theme:{background:'#18221d',foreground:'#dce8df',cursor:'#a4d4af'},linkHandler:{activate(){}}});
const fit = new FitAddon.FitAddon();
terminal.loadAddon(fit);
terminal.open(document.getElementById('terminal'));
terminal.parser.registerOscHandler(52,()=>true);
terminal.onData(data=>Termfaro.input(data));
terminal.onBinary(data=>Termfaro.binary(data));
terminal.onResize(size=>Termfaro.resize(size.cols,size.rows));
function resize(){if(document.documentElement.clientWidth>20&&document.documentElement.clientHeight>20){fit.fit();}}
new ResizeObserver(resize).observe(document.getElementById('terminal'));
window.receive=(id,encoded)=>{const bytes=Uint8Array.from(atob(encoded),ch=>ch.charCodeAt(0));terminal.write(bytes,()=>Termfaro.ack(id));};
window.focusTerminal=()=>terminal.focus();
resize();
Termfaro.ready();
