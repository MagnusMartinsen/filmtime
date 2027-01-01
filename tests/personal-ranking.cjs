const fs=require('fs'),vm=require('vm'),assert=require('assert');
const source=fs.readFileSync(require('path').join(__dirname,'../static/app.js'),'utf8');
const context=vm.createContext({});vm.runInContext(source.split('// PERSONAL_RANKING_START')[1].split('// PERSONAL_RANKING_END')[0].replace(': pure ranking also used by the regression suite.',''),context);
const pick=context.personalPicks,now=200000000;
for(const kind of ['movie','show']){
 const rows=Array.from({length:100},(_,i)=>({id:String(i),kind,genres:[i%2?'Drama':'Comedy'],imdbRating:7,imdbVotes:10000,watched:i===99}));
 let prefs={'0':{hidden:true},'1':{snoozedUntil:now+1000},'2':{sentiment:'like'},'4':{at:now-1000}};
 const first=pick(rows,prefs,new Set(),now,()=>0.5);assert.equal(first.length,32);assert(!first.some(m=>['0','1','4','99'].includes(m.id)));
 assert(first.slice(0,2).every(m=>m.genres[0]==='Comedy'),'taste lanes favor explicit likes');assert(first.some(m=>m.genres[0]==='Drama'),'discovery stays varied');
 for(const m of first)prefs[m.id]={...prefs[m.id],at:now};
 const second=pick(rows,prefs,new Set(),now+1,()=>0.5);assert(!second.some(m=>first.some(n=>n.id===m.id)),'persistent rotation across page reload');
 const third=pick(rows,{'0':{hidden:true},'1':{snoozedUntil:now+1}},new Set(rows.map(m=>m.id)),now,()=>0.5,100);assert(!third.some(m=>['0','1','99'].includes(m.id)),'never relax hidden, snoozed or watched exclusions');
 assert(pick(rows,{'1':{snoozedUntil:now-1}},new Set(),now,()=>0.5,100).some(m=>m.id==='1'),'snooze expires');
 assert.equal(new Set(first.map(m=>m.id)).size,first.length);
}
console.log('Personal ranking: film/TV, explicit taste, rotation, exclusion safety, snooze expiry passed');
