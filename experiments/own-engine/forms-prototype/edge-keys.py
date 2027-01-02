# PROTOTYPE, throwaway. What real form controls do in the installed Edge (headless), with trusted keys.
from playwright.sync_api import sync_playwright as P
H='''<form id=F onsubmit="event.preventDefault();S.push('submit:'+(event.submitter&&event.submitter.id))" onreset="S.push('reset')"><input id=t value="hello world"><input id=p type=password value=secret><input id=c type=checkbox><input id=r1 type=radio name=r><input id=r2 type=radio name=r checked><input id=r3 type=radio name=r>
<select id=s><option>one<option>two<option>three<option>two b</select><textarea id=a>abc
def</textarea><button id=b1 name=b1>Save</button><button id=b2>Two</button><a id=l href="#x">link</a></form><form id=G onsubmit="event.preventDefault();S.push('G')"><input id=g1><input id=g2></form><form onsubmit="event.preventDefault();S.push('H')"><input id=h1></form><script>S=[]</script>'''
with P() as p:
    b=p.chromium.launch(channel='msedge');pg=b.new_page();print(b.version)
    def new():pg.goto('about:blank');pg.set_content(H)
    J=pg.evaluate;K=pg.keyboard.press;F=lambda i:pg.focus('#'+i)
    for i in ['t','p','c','r2','s','a','b1','l','g1','h1']:
        new();F(i);K('Enter');print('Enter in',i,J('S'),'open' if J("document.querySelector('#s').matches(':open')") else '')
    new();pg.click('body',position={'x':500,'y':300});o=[]
    for _ in range(12):K('Tab');o.append(J('document.activeElement.id||document.activeElement.tagName'))
    print('tab order',o)
    new();F('s');K('Tab');print('tab into area sel',J('[document.activeElement.id,a.selectionStart,a.selectionEnd]'))
    new();F('r2');K('ArrowRight');print('radio right',J('[r3.checked,document.activeElement.id]'));K('ArrowRight');print('wraps',J('r1.checked'))
    new();F('s');K('ArrowDown');print('select down',J('s.value'));K('ArrowRight');print('right',J('s.value'));K('End');print('end',J('s.value'))
    for k in ['Space','F4','Alt+ArrowDown','Enter']:
        new();F('s');K(k);pg.wait_for_timeout(150);print('select',k,J("s.matches(':open')"))
    new();F('s');pg.keyboard.type('tw');print('type',J('s.value'))
    new();F('t');K('End');pg.keyboard.type('ab cd');n=[]
    for _ in range(5):K('Control+z');n.append(J('t.value'))
    print('undo steps',n)
    new();F('t');K('End');pg.keyboard.type('zz');K('Tab');F('g1');pg.keyboard.type('q');K('Control+z');K('Control+z');print('undo across fields',J('[t.value,g1.value,document.activeElement.id]'))
    new();F('p');K('Control+a');print('copy pw event',J("document.execCommand('copy')"))
    new();F('t');K('ArrowUp');print('up in line',J('t.selectionStart'));K('ArrowDown');print('down',J('t.selectionStart'))
    new();F('b1');pg.keyboard.down('Space');x=J('S.length');pg.keyboard.up('Space');print('space button down/up',x,J('S'))
    new();F('b1');pg.keyboard.down('Enter');print('enter button on down',J('S'));pg.keyboard.up('Enter')
    new();K('Tab');print('tab into text',J('[document.activeElement.id,t.selectionStart,t.selectionEnd]'))
    new();F('p');K('Control+a');K('Control+c');F('g1');K('Control+v');print('pw copied?',J('g1.value'))
    F('t');K('Control+a');K('Control+c');F('g1');K('Control+v');print('text copied?',J('g1.value'))
    new();F('t');K('End');pg.keyboard.type('ab');K('ArrowLeft');pg.keyboard.type('X');K('Control+z');print('undo after move',J('t.value'));K('Control+z');print(J('t.value'))
    new();F('s');K('Space');K('ArrowDown');K('Escape');print('esc in list',J('s.value'));K('Space');K('ArrowDown');K('Tab');print('tab in list',J('[s.value,document.activeElement.id]'))
    new();F('s');b0=pg.locator('#s').bounding_box();pg.mouse.move(b0['x']+5,b0['y']+5);pg.mouse.wheel(0,100);pg.wait_for_timeout(200);print('wheel on closed list',J('s.value'))
