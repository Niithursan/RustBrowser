//! The text that is copied, as Edge puts it on the clipboard: every expected text was read
//! from Edge's own clipboard on Windows after Ctrl+A or the same clicks and Ctrl+C. Unlike
//! Edge we leave soft hyphens out.

use own_engine::{
    Fonts, Input, Key, MAX_COPIED, Modifiers, Page, Picture, Resources, TooLong, Viewport,
};
use std::path::Path;

/// Letters are 6 pixels wide and lines 12 pixels high.
const LOOK: &str =
    "<!DOCTYPE html><meta charset=utf-8><style>body{margin:0;font:10px/12px monospace}</style>";

/// A page, and what is copied of all of it.
#[rustfmt::skip]
const WHOLE: &[(&str, &str)] = &[
    ("<p>one two</p><p>three</p>", "one two\n\nthree"),
    ("<div>a</div><div>b</div>", "a\nb"),
    ("a<br>b<br><br>c", "a\nb\n\nc"),
    ("<h1>Head</h1><div>text</div><h2>x</h2><p>y</p>", "Head\ntext\nx\ny"),
    ("<p style='margin:0'>a</p><p style='margin:0'>b</p>", "a\n\nb"),
    ("<p style='margin:0 0 4px'>a</p><p style='margin:0 0 5px'>b</p><p>c</p>", "a\n\nb\n\nc"),
    ("<div style='margin:20px 0'>a</div><div style='margin:20px 0'>b</div>", "a\nb"),
    ("<ul><li>one<li>two<ul><li>in<li>ner</ul><li>three</ul>after", "one\ntwo\nin\nner\nthree\nafter"),
    ("<ol><li>one<li>two</ol><p>after</p>", "one\ntwo\nafter"),
    ("<table><tr><td>a<td>b<tr><td>c<td>d</table>after", "a\tb\nc\td\nafter"),
    ("<table><tr><th>a<th>b<tbody><tr><td><td>d<tr><td>e<td></table><p>after</p>", "a\tb\nd\ne\t\nafter"),
    ("<table><caption>cap</caption><tr><td><p>a</p><p>b</p><td>c</table>x", "cap\na\n\nb\n\nc\nx"),
    ("<p>x</p><table><tr><td>a</table><table><tr><td>b</table>", "x\n\na\nb"),
    ("<table><tr><td>a<table><tr><td>in<td>ner</table><td>b</table>", "a\nin\tner\nb"),
    ("<pre>  one\n\ttwo  \n\nthree\n</pre>after", "  one\n\ttwo  \n\nthree\nafter"),
    ("<pre>one\ntwo</pre><pre>three</pre>", "one\ntwo\nthree"),
    ("<div style='white-space:pre-line'> one  two \n three </div>x", "one two\nthree\nx"),
    ("<div style='white-space:pre-wrap;width:60px'>one two   three four  </div>x", "one two   three four  \nx"),
    ("<p>a   b\n c</p>", "a b c"),
    ("<p> a <b> b </b> c </p>", "a b c"),
    ("<p>a<b> </b>b</p>", "a b"),
    ("<p style='width:40px'>one two three four</p>", "one two three four"),
    ("so&shy;ft a&nbsp;b &nbsp; c", "soft a b   c"),
    ("<p style='text-transform:uppercase'>straße abc</p>", "straße abc"),
    ("<p style='text-transform:capitalize'>one two</p>", "one two"),
    ("a <img alt=pic src=x> b", "a pic b"),
    ("a<img src='data:image/gif;base64,R0lGODlhAQABAAAAACw='  alt=pic>b", "apicb"),
    ("<p>a</p><hr><p>b</p>", "a\n\nb"),
    ("a<hr>b", "a\nb"),
    ("a<span style='display:none'>hid</span>b", "ab"),
    ("a<span style='visibility:hidden'>hid</span>b", "ab"),
    ("<div>a</div><div style='visibility:hidden'>hid</div><div>b</div>", "a\nb"),
    ("a<span style='user-select:none'>no</span>b", "ab"),
    ("<p>a</p><p style='user-select:none'>no</p><p>b</p>", "a\n\n\nb"),
    ("<p>a <span style='user-select:none'>no</span> b</p>", "a  b"),
    ("<style>i::before{content:'gen'}i::after{content:'post'}</style>a<i>b</i>c", "abc"),
    ("a<input value=field>b", "a\nfield\nb"),
    ("a<input type=button value=push>b", "ab"),
    ("a<button>push</button>b", "apushb"),
    ("a<select><option>one<option>two</select>b", "a\none\nb"),
    ("a<textarea>area\ntext</textarea>b", "a\narea\ntext\nb"),
    ("<label><input type=checkbox> tick</label> z", " tick z"),
    ("<div>a</div><div style='float:left'>f</div><div>b</div>", "a\nf\nb"),
    ("a<span style='float:left'>f</span>b", "afb"),
    ("<div>a</div><div style='position:absolute'>abs</div><div>b</div>", "a\nabs\nb"),
    ("a<span style='position:absolute'>abs</span>b", "aabsb"),
    ("a<span style='display:inline-block'>ib</span>b", "aibb"),
    ("a <span style='display:inline-block'> ib </span> b", "a ib b"),
    ("a<span style='display:inline-block'><p>x</p><p>y</p></span>b", "a\nx\n\ny\n\nb"),
    ("<div style='display:flex'><div>a</div><div>b</div></div>c", "a\nb\nc"),
    ("<div style='display:flex'><span>a</span><span>b</span></div>c", "a\nb\nc"),
    ("<div style='display:flex'>a<b>b</b>c</div>d", "a\nb\nc\nd"),
    ("<div style='display:grid'><div>a</div><div>b</div></div>c", "a\nb\nc"),
    ("<div style='display:inline-flex'><div>a</div><div>b</div></div>c", "a\nb\nc"),
    ("<details open><summary>sum</summary>body</details>x", "sum\nbody\nx"),
    ("<dl><dt>t<dd>d<dt>u<dd>e</dl>", "t\nd\nu\ne"),
    ("<blockquote>q</blockquote><p>a</p>", "q\na"),
    ("<div><div><div>a</div></div></div><div><p>b</p></div>c", "a\nb\n\nc"),
    ("<div></div><div>a</div><div></div><div></div><div>b</div>", "a\nb"),
    ("<p>a</p><p></p><p>b</p>", "a\n\nb"),
    ("<p>a</p><p>&nbsp;</p><p>b</p>", "a\n\n \n\nb"),
    ("<p>a</p><p><br></p><p>b</p>", "a\n\n\n\nb"),
    ("<p>a<br></p><p>b</p>", "a\n\nb"),
    ("<div>a<br></div><div>b</div>", "a\nb"),
    ("<br>a", "\na"),
    ("a<br>", "a"),
    ("<p>a</p> ", "a"),
    ("\n\n<p>a</p>\n\nb\n\n", "a\n\nb"),
    ("<a href=x>link</a> <a href=y>two</a>", "link two"),
    ("a<div>b</div>c", "a\nb\nc"),
    ("<span>a<div>b</div>c</span>d", "a\nb\ncd"),
    ("a<!-- c -->b", "ab"),
    ("a<wbr>b", "ab"),
    ("a&#8203;b&zwnj;c", "a\u{200b}b\u{200c}c"),
    ("<fieldset><legend>leg</legend>f</fieldset>x", "leg\nf\nx"),
    ("<center>a</center>b", "a\nb"),
    ("a<sup>2</sup>b", "a2b"),
    ("<q>quote</q>", "quote"),
    ("a\u{2028}b", "a\u{2028}b"),
    ("a\tb", "a b"),
    ("<p>a&#9;b</p>", "a b"),
    ("<pre>a&#13;b</pre>", "a\nb"),
    ("a<script>1</script>b", "ab"),
    ("<h1>a</h1><h2>b</h2><h3>c</h3>x", "a\nb\nc\nx"),
    ("<div>a</div>\n<div>b</div>\n", "a\nb"),
    ("<p>a</p>\n<div>b</div>", "a\n\nb"),
    ("<div>b</div><p>a</p>", "b\na"),
    ("<section><p>a</p></section><section><p>b</p></section>", "a\n\nb"),
    ("<ul><li><p>a</p><li><p>b</p></ul>", "a\n\nb"),
    ("<table><tr><td>a<td>b</table>", "a\tb"),
    ("<table><tr><td>a\n<td>b\n</tr>\n</table>\n<div>x</div>", "a\tb\nx"),
    ("a<object>fall</object>b", "afallb"),
    ("<span style='text-transform:uppercase'>ǆ i ŉ</span>", "ǆ i ŉ"),
    ("a<input>b", "a\nb"),
    ("a<input placeholder=ph>b", "a\nph\nb"),
    ("a<input type=password value=secret>b", "a\n••••••\nb"),
    ("a<input type=search value=s>b", "a\ns\nb"),
    ("a<input type=number value=5>b", "a\n5\nb"),
    ("a<input type=file>b", "aNo file chosenb"),
    ("a<input type=submit>b", "ab"),
    ("a<input type=hidden value=v>b", "ab"),
    ("a<textarea></textarea>b", "a\n\nb"),
    ("a<textarea>x\n</textarea>b", "a\nx\n\nb"),
    ("<div>a</div><input value=v><div>b</div>", "a\nv\nb"),
    ("a<input value=v> b", "a\nv\n b"),
    (" <input value=v> ", "v\n"),
    ("<input value='  v  w '>", "  v  w "),
    ("a<select></select>b", "a\nb"),
    ("a<select><optgroup label=g><option>one</select>b", "a\none\nb"),
    ("a<select><option label=l>one</select>b", "a\nl\nb"),
    ("a<img alt='' src=x>b", "ab"),
    ("a<img src=x>b", "ab"),
    ("a<img alt='two  words' src=x>b", "atwo  wordsb"),
    ("a<img style='display:block' alt=pic src=x>b", "apicb"),
    ("a<img style='visibility:hidden' alt=pic src=x>b", "ab"),
    ("a<img style='display:none' alt=pic src=x>b", "ab"),
    ("a<img style='user-select:none' alt=pic src=x>b", "ab"),
    ("<img alt=only src=x>", "only"),
    ("<div><img alt=pic src=x></div><div>b</div>", "pic\nb"),
    ("a<button style='display:block'>push</button>b", "apush\nb"),
    ("a<button><div>x</div><div>y</div></button>b", "a\nx\ny\nb"),
    ("a<button disabled>push</button>b", "apushb"),
    ("a<div style='overflow:hidden;height:0'>hid</div>b", "a\nb"),
    ("a<div style='overflow:hidden;width:0'>hid</div>b", "a\nb"),
    ("a<div style='height:0'>hid</div>b", "a\nhid\nb"),
    ("a<span style='position:absolute;left:-9999px'>off</span>b", "aoffb"),
    ("a<div style='position:absolute;overflow:hidden;width:1px;height:1px'>sr</div>b", "asrb"),
    ("a<span style='font-size:0'>zero</span>b", "azerob"),
    ("a<span style='opacity:0'>zero</span>b", "azerob"),
    ("a<div style='overflow:hidden;height:1px'>hid</div>b", "a\nhid\nb"),
    ("a<div style='position:absolute;clip:rect(0,0,0,0)'>sr</div>b", "asrb"),
    ("a<span style='display:inline-table'>it</span>b", "a it b"),
    ("a <table style='display:inline-table'><tr><td>x<td>y<tr><td>z</table> b", "a  \nx\ty\nz\n  b"),
    ("<div style='display:table'><div style='display:table-row'><div style='display:table-cell'>a</div><div style='display:table-cell'>b</div></div></div>c", "a\tb\nc"),
    ("<div style='display:table-cell'>a</div><div style='display:table-cell'>b</div>c", "a\tbc"),
    ("<table><tr><td rowspan=2>a<td>b<tr><td>c</table>", "a\tb\nc"),
    ("<table><tr><td>a<td colspan=2>b<tr><td>c<td>d<td>e</table>", "a\tb\nc\td\te"),
    ("<table><tr><td><tr><td>b<td>c</table>", "b\tc"),
    ("<table><tr><td><td><tr><td><td>x</table>y", "x\ny"),
    ("<table><tr><td>a</table>b<table><tr><td>c<td>d</table>", "a\nb\nc\td"),
    ("<table><tfoot><tr><td>foot<tbody><tr><td>body<thead><tr><td>head</table>", "foot\nbody\nhead"),
    ("<table><tr style='display:none'><td>h<td>i<tr><td>a<td>b</table>", "a\tb"),
    ("<table><tr><td style='display:none'>h<td>a<td>b</table>", "a\tb"),
    ("<table><tr><td>a<td style='user-select:none'>n<td>b</table>", "a\tb"),
    ("<table><tr><td>a<td style='visibility:hidden'>n<td>b</table>", "a\t\tb"),
    ("<table><tr><td>a<td><img src=x><td>b</table>", "a\t\tb"),
    ("<table><tr><td><br><td>b</table>", "\nb"),
    ("a<span style='display:block'>b</span>c", "a\nb\nc"),
    ("<div style='display:inline'>a</div><div style='display:inline'>b</div>", "ab"),
    ("<p style='display:inline'>a</p>b", "ab"),
    ("<p style='display:inline-block'>a</p>b", "ab"),
    ("<p style='float:left'>a</p>b", "ab"),
    ("<ul style='display:flex'><li>a<li>b</ul>c", "a\nb\nc"),
    ("<div style='display:flex'><button>a</button><button>b</button></div>c", "a\nb\nc"),
    ("<div style='display:flex'><a>a</a> <a>b</a></div>c", "a\nb\nc"),
    ("<div style='display:flex'><p>a</p><p>b</p></div>c", "a\n\nb\n\nc"),
    ("<div style='display:flex'><div style='order:2'>a</div><div>b</div></div>c", "a\nb\nc"),
    ("a <br> b", "a\nb"),
    ("a <br>\n b", "a\nb"),
    ("a<br><div>b</div>", "a\nb"),
    ("a <div> b </div> c", "a\nb\nc"),
    ("a <span> </span> b", "a b"),
    ("<div> </div>a", "a"),
    ("<div>a</div> <span> </span><div>b</div>", "a\nb"),
    ("<pre>a \n b</pre>", "a \n b"),
    ("<pre>\n\na</pre>", "\na"),
    ("<pre>a\n\n</pre>b", "a\n\nb"),
    ("<p style='white-space:nowrap'>a  b\nc</p>", "a b c"),
    ("<div style='white-space:pre-line'>a \n\n b\n</div>c", "a\n\nb\nc"),
    ("a<span style='white-space:pre'>  b  </span> c", "a  b   c"),
    ("<ul><li>a</li>\n<li>b</li>\n</ul>\n<p>c</p>", "a\nb\nc"),
    ("<ul><li><li>b</ul>", "\nb"),
    ("<ol><li><br><li>b</ol>", "\nb"),
    ("<picture><source><img alt=p src=x></picture>a", "pa"),
    ("<p>a<p>b<div>c</div><p>d", "a\n\nb\n\nc\nd"),
    ("<h1>a</h1><p>b</p><h1>c</h1>", "a\nb\n\nc"),
    ("<address>a</address><p>b</p><address>c</address>", "a\nb\n\nc"),
    ("<main><article><h1>a</h1><p>b</p></article></main><footer>c</footer>", "a\nb\n\nc"),
    ("漢字<br>かな", "漢字\nかな"),
    ("<p>한국\n어</p>", "한국 어"),
    ("<p>漢\n字</p>", "漢 字"),
    ("a&shy;&nbsp;&shy;b", "a b"),
    ("&nbsp;a&nbsp;", " a "),
    ("&zwj;&#x200e;a", "\u{200d}\u{200e}a"),
    ("a\u{feff}b", "a\u{feff}b"),
    ("a&#x2028;<br>b", "a\u{2028}\nb"),
    ("<span dir=rtl>שלום a</span>", "שלום a"),
    ("<bdo dir=rtl>abc</bdo>", "abc"),
    ("<div>a<p>b</p></div>c", "a\nb\n\nc"),
    ("<p>a<span style='float:right'>f</span></p><p>b</p>", "af\n\nb"),
    ("<p><span style='position:absolute'>abs</span></p><p>b</p>", "abs\n\nb"),
    ("<div style='float:left'><p>a</p></div><div>b</div>", "a\n\nb"),
    ("<span style='display:inline-block'>a</span><span style='display:inline-block'>b</span>", "ab"),
    ("<span style='display:inline-block'>a</span> <span style='display:inline-block'>b</span>", "a b"),
    ("a<br><br>", "a\n"),
    ("<p>a</p><p><br></p>", "a\n\n"),
    ("<p>a</p><p></p>", "a"),
    ("<p>a</p><hr>", "a\n\n"),
    ("a<img alt=pic src=x>", "apic"),
    ("a<img src=x>", "a"),
    ("<p>a</p><img src=x>", "a\n\n"),
    ("a<hr>", "a\n"),
    ("a<button>x</button>", "ax"),
    ("a <button></button>", "a "),
    ("<p>a</p><input type=checkbox>", "a\n\n"),
    ("<p>a</p><div style='height:9px'></div>", "a\n\n"),
    ("<ul><li>a<li></ul>", "a\n"),
    ("<table><tr><td>a<td></table>", "a\t"),
    ("<table><tr><td>a<td><tr><td><td></table>", "a\t\n"),
    ("<p>a</p><p style='user-select:none'>n</p>", "a"),
    ("<p style='user-select:none'>n</p><p>a</p>", "a"),
    ("<p>a</p><p style='visibility:hidden'>n</p>", "a"),
    ("<img src=x><p>a</p>", "\na"),
    ("<hr><p>a</p>", "a"),
    ("<div></div><p>a</p>", "a"),
    ("<ul><li></li><li>a</ul>", "\na"),
    ("<table><tr><td><td>a</table>", "a"),
    ("<input type=checkbox><p>a</p>", "\na"),
    ("<p><br></p><p>a</p>", "\na"),
    ("<div style='height:9px'></div><p>a</p>", "\na"),
    ("a<div style='overflow:hidden;height:0;padding:5px'>hid</div>b", "a\nhid\nb"),
    ("a<div style='overflow:hidden;height:0;border:1px solid'>hid</div>b", "a\nhid\nb"),
    ("a<div style='overflow:hidden;height:0'><div style='position:absolute'>abs</div>x</div>b", "a\nabs\nb"),
    ("a<div style='overflow:hidden;height:0'><img alt=pic src=x></div>b", "a\nb"),
    ("a<div style='overflow:hidden;height:0'><div>x</div><div>y</div></div>b", "a\nb"),
    ("a<div style='overflow:hidden;max-height:0'><p>x</p></div>b", "a\n\nb"),
    ("<div style='overflow:hidden;height:0'>x</div>b", "b"),
    ("a<input value='x  y'>b", "a\nx  y\nb"),
    ("a<textarea>  x  y </textarea>b", "a\n  x  y \nb"),
    ("a<select><option>  one  two </select>b", "a\none two\nb"),
    ("a<input type=reset>b", "ab"),
    ("a<input type=button value='x'>b", "ab"),
    ("a<input type=radio>b", "ab"),
    ("a<input type=email value=v>b", "a\nv\nb"),
    ("a<input type=url value=v>b", "a\nv\nb"),
    ("a<input type=tel value=v>b", "a\nv\nb"),
    ("a<input type=foo value=v>b", "a\nv\nb"),
    ("a<input value=v style='display:block'>b", "a\nv\nb"),
    ("a<input value=v disabled>b", "a\nv\nb"),
    ("a<input value=v readonly>b", "a\nv\nb"),
    ("a<input value=v style='user-select:none'>b", "a\nv\nb"),
    ("<p>a<input value=v></p><p>b</p>", "a\nv\n\nb"),
    ("<table><tr><td>a<td><input value=v><td>b</table>", "a\t\nv\nb"),
    ("<table><tr><td>a<td><input><td>b</table>", "a\t\nb"),
    ("a<input value=v><input value=w>b", "a\nv\nw\nb"),
    ("a<textarea>x</textarea><br>b", "a\nx\n\nb"),
    ("a<select><option>one<option selected>two</select>b", "a\ntwo\nb"),
    ("a<select><option></select>b", "a\nb"),
    ("a<select style='visibility:hidden'><option>x</select>b", "a\nb"),
    ("a<input value=v type=password placeholder=ph>b", "a\n•\nb"),
    ("a<input type=password>b", "a\nb"),
    ("a<input type=file multiple>b", "aNo file chosenb"),
    ("<div>a</div><button>x</button><div>b</div>", "a\nx\nb"),
    ("<div>a<button>x</button></div>b", "ax\nb"),
    ("<fieldset><legend>l</legend><p>f</p></fieldset>x", "l\nf\n\nx"),
    ("a<fieldset>f</fieldset>b", "af\nb"),
    ("x<br><fieldset><legend>l</legend>f</fieldset>", "x\nl\nf"),
    ("<div>x</div><details open><summary>s</summary><p>body</p></details>a", "x\ns\nbody\n\na"),
    ("<details open><summary>s</summary>b<div>c</div></details>a", "s\nb\nc\na"),
    ("a<span> <img alt=pic src=x> </span>b", "a pic b"),
    ("<div style='display:inline-grid'><div>a</div></div>b", "a\nb"),
    ("<table style='float:left'><tr><td>a<tr><td>b</table>c", "a\nb\nc"),
    ("<table style='position:absolute'><tr><td>a<tr><td>b</table>c", "a\nb\nc"),
    ("<div style='display:table-row'><div style='display:table-cell'>a</div></div>b", "a\nb"),
    ("<div style='display:table-row'>a</div><div style='display:table-row'>b</div>", "a\nb"),
    ("<div style='display:table-row-group'>a</div>b", "a\nb"),
    ("<span style='display:list-item'>a</span>b", "a\nb"),
    ("<table><colgroup><col></colgroup><tr><td>a</table>b", "a\nb"),
    ("<table><tr><td>a</td> <td>b</td> </tr> <tr> <td>c</table>", "a\tb\nc"),
    ("<table><tr><td rowspan=2>a<td>b<tr><td>c<td>d<tr><td>e<td>f</table>", "a\tb\nc\td\ne\tf"),
    ("<table><tr><td>a<tr><td rowspan=2>b<td>c<tr><td>d</table>", "a\nb\tc\nd"),
    ("x<table><tr><td>a<td>b</table>", "x\na\tb"),
    ("x<div style='float:left'><table><tr><td>a<td>b</table></div>y", "x\na\tb\ny"),
    ("<table><tr><td><div>a</div><td><div>b</div></table>", "a\nb"),
    ("<table><tr><td><table><tr><td>a</table><td>b</table>", "a\nb"),
    ("<p>a <br> </p><p>b</p>", "a\n\nb"),
    ("<p>a<br><br></p><p>b</p>", "a\n\n\nb"),
    ("<p>a <span style='display:none'>x</span> b</p>", "a b"),
    ("<p>a <!-- --> b</p>", "a b"),
    ("a<span style='white-space:pre'>\n</span>b", "a\nb"),
    ("<p>a <span style='float:left'>f</span> b</p>", "a fb"),
    ("<p>a <span style='position:absolute'>f</span> b</p>", "a fb"),
    ("<p>a <img src=x> b</p>", "a  b"),
    ("<div>a <div>b</div> c</div>", "a\nb\nc"),
    ("<pre>a\n<b>\nb</b></pre>c", "a\n\nb\nc"),
    ("<pre><div>a\n</div>b</pre>", "a\nb"),
    ("<pre>a\n</pre><pre>b\n</pre>", "a\nb"),
    ("<div style='white-space:pre-wrap'>a \n</div>b", "a \nb"),
    ("<p style='user-select:none'>a<b style='user-select:text'>b</b></p>c", "b\n\nc"),
    ("<p>x</p><p>a<b style='user-select:none'>b</b></p><p>c</p>", "x\n\na\n\nc"),
    ("<p>x</p><div style='user-select:none'><p>n</p><p>m</p></div><p>c</p>", "x\n\n\n\nc"),
    ("x<br style='user-select:none'>y", "xy"),
    ("<table><tr><td>a<tr style='user-select:none'><td>n<tr><td>b</table>", "a\nb"),
    ("<p>one two</p> <ul><li>li one<li>li two</ul><p>x<br>line two<br><br>end</p><pre>a b\nc d\n</pre>", "one two\n\nli one\nli two\nx\nline two\n\nend\n\na b\nc d"),
    // Pages made at random.
    ("<table><caption><br>two<textarea>ta</textarea><img src=x></caption><tr><td colspan=2><div style=display:flex><dl><dt>  lead<textarea>ta</textarea><span style='user-select:none'>no</span><dd><br> <textarea>ta</textarea>five</dl></div>\n<table><tr><td> lead</td></tr>\n</table></td>\n</tr>\n</table>\n", "\ntwo\nta\n\nlead\nta\n\nta\nfive\nlead"),
    ("<table><tr><td rowspan=2></td>\n<td colspan=2><button>push</button><sup>2</sup></td><td> <a href=q>link</a><span style='display:inline-block'>ib</span></td></tr><tr><td colspan=2></td>\n<td><img src=x><textarea>ta</textarea></td></tr>\n</table><p>x\nytrail </p><ol><li><img alt='pic' src=x></li><li></li></ol>", "push2\tlinkib\n\nta\nx ytrail\n\npic\n"),
    ("<p>oneone</p> <fieldset><legend>five<a href=q>link</a> </legend><p>one</p> <h2></h2><table><tr><td>two words<textarea>ta</textarea><code>c d</code></td>\n<td> <span style='display:inline-block'>ib</span></td>\n</tr>\n<tr><th></th><td>two wordsso&shy;ftx\ny<span style='user-select:none'>no</span></td></tr><tr><th colspan=2>five</th><th><img alt='pic' src=x></th>\n</tr></table></fieldset>", "oneone\n\nfivelink\none\n\ntwo words\nta\nc d\tib\ntwo wordssoftx y\nfive\tpic"),
    ("<table><tr><td>twothree four</td></tr><tr><th colspan=2>one</th>\n<th rowspan=2> <b>bold</b><span style='float:left'>fl</span></th><th colspan=2><p> a  b<select><option>o1<option>o2</select><br>\n</p><p>so&shy;fttwo</p><h2></h2></th></tr>\n<tr><td> three fourit&nbsp;is</td><th colspan=2></th>\n</tr>\n</table>\n", "twothree four\none\tboldfl\t\na b\no1\n\n\nsofttwo\n\nthree fourit is\t"),
    ("<table><tr><td>it&nbsp;is<br><a href=q>link</a> </td>\n</tr>\n<tr><td rowspan=2><table><caption><span style='text-transform:uppercase'>up</span> one</caption><tr><td colspan=2></td>\n<td rowspan=2><p>five</p>\n<ul><li>two</li>\n<li></li><li>five</li></ul></td></tr></table><hr> </td>\n</tr></table> ", "it is\nlink\nup one\nfive\n\ntwo\nfive\n"),
    ("<ol><li>onethree four<ol><li><ol><li>five<select><option>o1<option>o2</select><span style='white-space:pre'>p  q\nr</span>\n</li>\n</ol></li><li><span style='white-space:pre'>p  q\nr</span>two<span style='display:inline-block'>ib</span><ol><li>it&nbsp;is</li></ol></li><li> <ul><li>  </li>\n</ul></li></ol></li></ol> <ul><li>one<span style='position:absolute'>abs</span>two</li></ul><pre>c d\n</pre>", "onethree four\nfive\no1\np  q\nr\np  q\nrtwoib\nit is\noneabstwo\nc d"),
    ("<table><tr><td>five three four<span style='position:absolute'>abs</span></td><th rowspan=2>five\n\u{e9}</th>\n<td><img src=x>x\ny</td></tr><tr><td colspan=2>one<span style='display:inline-block'>ib</span><a href=q>link</a></td>\n<th><img alt='pic' src=x></th></tr>\n<tr><td colspan=2></td>\n<td><b>bold</b><span style='visibility:hidden'>inv</span></td><td rowspan=2><hr> <h2> <i> it </i> </h2>\n</td></tr></table> ", "five three fourabs\tfive \u{e9}\tx y\noneiblink\tpic\nbold\t\nit"),
    ("<table><tr><td></td><th rowspan=2> <textarea>ta</textarea></th>\n<td colspan=2><img alt='pic' src=x></td>\n</tr>\n<tr><td rowspan=2>twoonefive</td>\n<th> <span style='float:left'>fl</span> <p><br>\n<br>\n</p> <h2>two</h2></th>\n<td>two words<br>\n<!-- c --></td></tr><tr><th> <span style='white-space:pre'>p  q\nr</span><button>push</button>two words</th>\n</tr></table> ", "ta\npic\ntwoonefive\tfl\n\n\n\ntwo\ntwo words\np  q\nrpushtwo words"),
    ("<table><tr><td rowspan=2>oneit&nbsp;is <span style='position:absolute'>abs</span>\n</td>\n<td colspan=2><div style=display:inline-block><blockquote>so&shy;ft </blockquote><div style=float:left>twoone</div>\n<p>two<b>bold</b>three four</p>\n</div> <p></p><p>three four one</p></td><td colspan=2></td></tr></table>\n<dl><dt><br><b>bold</b><dd></dl><div><p>three four</p>\n</div>\n", "oneit isabs\t\nsoft\ntwoone\ntwoboldthree four\n\nthree four one\n\n\nbold\nthree four"),
    (" <i> it </i> five lead\n<div style=user-select:none><fieldset><legend><input type=checkbox>fivefive<input value=val></legend><p> <i> it </i> <span style='visibility:hidden'>inv</span>one</p><ol><li></li></ol>\n<br>\n\n</fieldset>\n<span style='position:absolute'>abs</span>two<select><option>o1<option>o2</select></div> <h2>  <img src=x></h2> ", "it five lead\nval\n\n\no1\n"),
    ("<table><tr><td> lead</td>\n</tr><tr><td rowspan=2><span style='display:inline-block'>ib</span>one<!-- c --></td></tr>\n<tr><td rowspan=2><span style='text-transform:uppercase'>up</span>two</td>\n<td rowspan=2>three four<span style='position:absolute'>abs</span></td>\n<th><button>push</button>two</th>\n</tr>\n</table>\n<p> twothree four </p>", "lead\nibone\nuptwo\tthree fourabs\tpushtwo\ntwothree four"),
    ("<ol><li></li>\n<li></li></ol>\n<blockquote><table><tr><th rowspan=2>a  btwo words<img alt='pic' src=x></th>\n<th>three four<!-- c -->one </th>\n</tr></table>\n<table><tr><td colspan=2>so&shy;fttwo  <i> it </i> </td></tr>\n<tr><th colspan=2></th></tr>\n<tr><td>three four<span style='position:absolute'>abs</span><br>\nthree four</td></tr></table><p>one<img src=x>one </p></blockquote>\n", "\na btwo wordspic\tthree fourone\nsofttwo it\nthree fourabs\nthree four\noneone"),
    ("<blockquote><p>three four<textarea>ta</textarea>two</p> lead <fieldset><legend><br>\nx\nyonethree four</legend><div style=user-select:none><span style='display:none'>hid</span>fiveone</div><table><tr><th>two</th>\n<th colspan=2><br>\n</th>\n<td><a href=q>link</a>two</td>\n</tr>\n</table><ol><li><button>push</button> onetwo</li><li>x\nytwo<!-- c --></li>\n</ol></fieldset></blockquote>\n<p>trail two</p>\n<hr>\n", "three four\nta\ntwo\n\nlead\nx yonethree four\ntwo\t\nlinktwo\npush onetwo\nx ytwo\ntrail two\n\n"),
    ("<p><br>oneso&shy;ft<span style='float:left'>fl</span></p><div style=user-select:none><h2><select><option>o1<option>o2</select>x\nytrail <span style='float:left'>fl</span></h2><table><tr><th colspan=2><p><a href=q>link</a><sup>2</sup> two</p> </th></tr></table><ul><li><br>\n<sup>2</sup>it&nbsp;is</li><li>trail </li>\n<li></li>\n</ul> </div>\n<p>x\ny </p> ", "\nonesoftfl\n\n\no1\n\nx y"),
    ("<div>a</div><div><input type=submit value=R></div><div>b</div>", "a\nb"),
    ("<div>a</div><input type=reset><div>b</div>", "a\nb"),
    ("<p>a</p><p><input type=button value=R></p><p>b</p>", "a\n\n\nb"),
    ("<table><tr><td>a<td><input type=submit><td>c</table>", "a\t\tc"),
    ("<table><tr><td>a<tr><td><input type=submit><tr><td>c</table>", "a\nc"),
    ("<div>a</div><div><input type=range></div><div>b</div>", "a\n\nb"),
    ("<div>a</div><div><input type=color></div><div>b</div>", "a\n\nb"),
    // Edge copies the words twice if the picture is missing; that is left out here.
    ("a<input type=image alt=Alt title=T src='data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7'>b", "aAltb"),
    ("a<input type=image title=T value=V src='data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7'>b", "aTb"),
    ("a<input type=image value=V src='data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7'>b", "aVb"),
    ("a<input type=image src='data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7'>b", "aSubmitb"),
    // What is last in a block has no box, and what is around the block is no block.
    ("q<b><p>a<link></p></b>zz", "q\nazz"),
    ("q<b><div><b>a</b><!--x--></div></b>zz", "q\nazz"),
    ("q<div style='display:inline-block'><p>a<!--x--></p>k</div>zz", "q\nakzz"),
    ("q<div><p>a<link></p></div>zz", "q\na\n\nzz"),
    ("q<table><tr><td><p>a<link></p><td>b</table>zz", "q\na\n\nb\nzz"),
    // White space directly in a table.
    ("<ul style='display:inline-table'> <li style='display:inline-block'>a</li> <li style='display:inline-block'>b</li></ul>", "ab"),
];

/// Paragraphs, blocks and a table, and another page of lists, line breaks and `<pre>`.
const BLOCKS: &str = "<p>one two three</p><p>four <b>bold</b> five</p><div>six</div><div>seven</div><table cellspacing=0 cellpadding=0><tr><td>aa<td>bb<tr><td>cc<td>dd</table>";
const LINES: &str = "<p style='margin:0 0 12px'>one two</p> <ul style='margin:0;padding:0'><li>li one<li>li two</ul><p style='margin:0 0 12px'>x<br>line two<br><br>end</p><pre style='margin:0;font:inherit'>a b\nc d\n</pre>";

/// A triple-click on the first letter, and what is copied then: paragraphs in cells of a
/// table, ones with white space after them, and lines of a `<pre>` made of elements.
#[rustfmt::skip]
const PARAGRAPHS: &[(&str, &str)] = &[
    ("<table><tr><td><div>one<p>two<p>three</div></td></tr></table>", "one"),
    ("<table><tr><td><p>one<p>two<tr><td>x</table>", "one"),
    ("<table><tr><td>one<br>two<tr><td>x</table>", "one"),
    ("<table><tr><td>one<p></p>two<tr><td>x</table>", "one"),
    ("<table><tr><td><pre>one\ntwo</pre><tr><td>x</table>", "one"),
    ("<div style='display:table-cell'><p>one<p>two</div><p>x", "one"),
    ("<table><caption>one<p>two</caption><tr><td>x</table>", "one\n"),
    ("<div>one<p>two</div>", "one\n"),
    ("<div><span>one</span>\n<p>two</div>", "one\n"),
    ("<div><span>one</span>\n<p>\n<p>two</div>", "one\n\n"),
    ("<span>one</span><p><p>two", "one\n"),
    ("<pre><span>one</span>\n<span>two</span></pre>", "one\n"),
    ("<pre><span>one</span>\ntwo</pre>", "one\n"),
    ("<pre><code><span><span>one</span></span>\n<span>two</span>\n</code></pre>", "one\n"),
    ("<p>one<br><p>two", "one\n\n"),
    ("<div><p>one<br></div>two", "one\n\n"),
    ("<p>one<br>x<p>two", "one\n"),
    ("<div>one<br><p>two</div>", "one\n"),
];

/// Points where the letters of Edge's font, which are narrower, are the same ones as ours.
/// Where the button went down, for how many clicks, where it came up if it was dragged, and
/// what is copied then.
type Marked = ((f32, f32), u8, Option<(f32, f32)>, &'static str);

#[rustfmt::skip]
const IN_BLOCKS: &[Marked] = &[
    ((30.0, 5.0), 2, None, "two "),
    ((30.0, 5.0), 3, None, "one two three\n\n"),
    ((20.0, 29.0), 3, None, "four bold five\n\n"),
    ((20.0, 5.0), 3, Some((20.0, 30.0)), "one two three\n\nfour bold five\n\n"),
    ((78.0, 5.0), 1, Some((10.0, 30.0)), "\nfo"),
    ((0.0, 5.0), 1, Some((0.0, 30.0)), "one two three\n\n"),
    ((3.0, 72.0), 3, None, "seven\n"),
    ((3.0, 60.0), 3, None, "six\n"),
    ((60.0, 5.0), 2, None, "three"),
    ((60.0, 5.0), 2, Some((30.0, 5.0)), "two three"),
    ((3.0, 60.0), 2, None, "six"),
    ((3.0, 72.0), 2, None, "seven"),
    ((3.0, 84.0), 2, None, "aa"),
    ((14.0, 84.0), 2, None, "bb"),
    ((3.0, 84.0), 3, None, "aa"),
    ((14.0, 84.0), 3, None, "bb"),
    ((14.0, 96.0), 3, None, "dd"),
    ((14.0, 96.0), 2, None, "dd"),
    ((30.0, 5.0), 2, Some((30.0, 29.0)), "two three\n\nfour bold"),
    ((3.0, 5.0), 2, Some((30.0, 5.0)), "one two"),
    ((30.0, 5.0), 2, Some((3.0, 5.0)), "one two"),
    ((60.0, 5.0), 2, Some((30.0, 29.0)), "three\n\nfour bold"),
    ((3.0, 5.0), 3, Some((14.0, 96.0)), "one two three\n\nfour bold five\n\nsix\nseven\naa\tbb\ncc\tdd"),
    ((30.0, 5.0), 1, Some((200.0, 5.0)), "wo three"),
    ((30.0, 5.0), 1, Some((200.0, 29.0)), "wo three\n\nfour bold five"),
];
#[rustfmt::skip]
const IN_LINES: &[Marked] = &[
    ((8.0, 5.0), 2, None, "one "),
    ((8.0, 5.0), 3, None, "one two\n\n"),
    ((8.0, 29.0), 2, None, "li "),
    ((8.0, 29.0), 3, None, "li one\n"),
    ((8.0, 41.0), 2, None, "li "),
    ((8.0, 41.0), 3, None, "li two\n"),
    ((8.0, 65.0), 2, None, "line "),
    ((8.0, 65.0), 3, None, "line two\n"),
    ((8.0, 89.0), 2, None, "end"),
    ((8.0, 89.0), 3, None, "end\n\n"),
    ((8.0, 101.0), 3, None, "a b\n"),
    ((8.0, 125.0), 3, None, "c d"),
    ((8.0, 137.0), 3, None, "c d"),
];

fn load(html: &str) -> Page {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let fonts = Fonts::new(Fonts::NAMES.map(|name| std::fs::read(dir.join(name)).unwrap()));
    let resources = Resources {
        fonts,
        ..Resources::default()
    };
    let html = format!("{LOOK}{html}");
    let mut page = Page::load(html.as_bytes(), "rust-browser:test/x", resources);
    assert!(page.set_viewport(Viewport {
        width: 800,
        height: 600,
        scale: 1.0,
        scrollbar: 0,
    }));
    page
}

fn select_all(page: &mut Page) {
    page.input(Input::Key {
        key: Key::Character('a'),
        modifiers: Modifiers {
            control: true,
            ..Modifiers::default()
        },
    });
}

#[test]
fn a_whole_page_is_copied_as_edge_copies_it() {
    let mut wrong = String::new();
    for (html, expected) in WHOLE {
        let mut page = load(html);
        select_all(&mut page);
        let copied = page.selected_text().unwrap();
        if copied != *expected {
            wrong += &format!("{html:?}\n  Edge {expected:?}\n  ours {copied:?}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

#[test]
fn what_the_pointer_marked_is_copied_as_edge_copies_it() {
    let mut wrong = String::new();
    for (html, marked) in [(BLOCKS, IN_BLOCKS), (LINES, IN_LINES)] {
        for &((x, y), times, to, expected) in marked {
            let mut page = load(html);
            for clicks in 1..=times {
                page.input(Input::PointerPressed {
                    x,
                    y,
                    clicks,
                    shift: false,
                });
                let (x, y) = to.filter(|_| clicks == times).unwrap_or((x, y));
                page.input(Input::PointerMoved { x, y, held: true });
                page.input(Input::PointerReleased {
                    x,
                    y,
                    control: false,
                });
            }
            let copied = page.selected_text().unwrap();
            if copied != expected {
                wrong += &format!(
                    "{:?} {times} {to:?}\n  Edge {expected:?}\n  ours {copied:?}\n",
                    (x, y)
                );
            }
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

#[test]
fn a_paragraph_is_copied_as_edge_copies_it() {
    let mut wrong = String::new();
    for (html, expected) in PARAGRAPHS {
        // Its first line is at the top.
        let mut page = load(&format!("<style>p, pre {{ margin: 0 }}</style>{html}"));
        press(&mut page, 3);
        let copied = page.selected_text().unwrap();
        if copied != *expected {
            wrong += &format!("{html:?}\n  Edge {expected:?}\n  ours {copied:?}\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

#[test]
fn a_text_that_is_too_long_is_not_copied() {
    // The title of a picture without a description is copied, but takes no room.
    let copied = |length| {
        let mut page = load(&format!("<img src=x title='{}'>", "a".repeat(length)));
        select_all(&mut page);
        page.selected_text().map(|text| text.len())
    };
    assert_eq!(copied(MAX_COPIED), Ok(MAX_COPIED));
    assert_eq!(copied(MAX_COPIED + 1), Err(TooLong));

    // Marked up to the start of the text after a paragraph, whose line breaks come last.
    let look = "body{line-height:400px}p{margin:0;line-height:12px}img{display:block;width:9px;height:9px}";
    let paragraph = |length| {
        let title = "a".repeat(length);
        let mut page = load(&format!(
            "<style>{look}</style><p>a<img src=x title='{title}'></p>b"
        ));
        page.input(Input::PointerPressed {
            x: 0.0,
            y: 5.0,
            clicks: 1,
            shift: false,
        });
        page.input(Input::PointerMoved {
            x: 0.0,
            y: 300.0,
            held: true,
        });
        page.selected_text().map(|text| text.len())
    };
    let text = paragraph(1);
    let breaks = text.unwrap_or_default().saturating_sub(1);
    assert!(breaks > 0, "{text:?}");
    assert_eq!(paragraph(MAX_COPIED - breaks), Ok(MAX_COPIED));
    assert_eq!(paragraph(MAX_COPIED + 1 - breaks), Err(TooLong));
}

#[test]
fn what_a_list_holds_does_not_lead_past_the_end_of_what_is_marked() {
    let look = "<style>*{user-select:text}p,select{margin:0;display:block}</style>";
    let mut page = load(&format!(
        "{look}<p>one</p><select size=3><option>two<option>three</select><p>rest</p>"
    ));
    page.input(Input::PointerPressed {
        x: 1.0,
        y: 5.0,
        clicks: 1,
        shift: false,
    });
    for y in [20.0, 30.0, 45.0] {
        page.input(Input::PointerMoved {
            x: 12.0,
            y,
            held: true,
        });
        let text = page.selected_text().unwrap();
        assert!(
            text.starts_with("one") && !text.contains("rest"),
            "{text:?}"
        );
    }
}

#[test]
fn a_menu_knows_whether_it_is_on_marked_text() {
    let mut page = load("<p style=margin:0>one <a href=q>link</a></p><p>two</p>");
    assert!(!page.menu_at(3.0, 5.0).marked);
    select_all(&mut page);
    assert!(page.menu_at(3.0, 5.0).marked);
    let on_link = page.menu_at(30.0, 5.0);
    assert!(on_link.marked && on_link.link.is_some());
    // A click takes it away.
    press(&mut page, 1);
    assert!(!page.menu_at(3.0, 5.0).marked);

    // A scrollbar is no marked text, and leaves it marked.
    let mut page = load("<p>one</p><div style=height:5000px></div>");
    page.set_viewport(Viewport {
        width: 800,
        height: 600,
        scale: 1.0,
        scrollbar: 15,
    });
    select_all(&mut page);
    assert!(!page.menu_at(795.0, 300.0).marked);
    assert!(page.selected_text().unwrap().contains("one"));
}

/// Clicks this many times in a row on the first letter.
fn press(page: &mut Page, clicks: u8) {
    let (x, y) = (3.0, 5.0);
    page.input(Input::PointerPressed {
        x,
        y,
        clicks,
        shift: false,
    });
    page.input(Input::PointerReleased {
        x,
        y,
        control: false,
    });
}

#[test]
fn nothing_marked_gives_no_text() {
    let mut page = load("<p>one</p>");
    assert_eq!(page.selected_text(), Ok(String::new()));
}

#[test]
fn marked_text_that_no_longer_shows_is_not_copied() {
    let look = "@media (max-width:500px){i{display:none}b{visibility:hidden}}";
    let mut page = load(&format!(
        "<style>{look}</style><p>one<i> two</i><b> three</b> four"
    ));
    select_all(&mut page);
    assert_eq!(page.selected_text().as_deref(), Ok("one two three four"));
    page.set_viewport(Viewport {
        width: 400,
        height: 600,
        scale: 1.0,
        scrollbar: 0,
    });
    // The page is styled again for its new size.
    page.draw(&mut Picture::new(400, 600).unwrap());
    assert_eq!(page.selected_text().as_deref(), Ok("one four"));
}
