# python results.py OUT: puts what the programs measured into one file, without any words of the pages.
import json, os, re, sys
def get(n):
    p = f'out/{n}.json'
    return json.load(open(p, encoding='utf8')) if os.path.exists(p) else None
SCRIPT = ['hn', 'crontab', 'govuk', 'rustbook', 'goplay', 'wikisort', 'crates', 'pydocs']
EARLIER = ['govsearch', 'govcalc', 'govnews', 'govread', 'govtax', 'wikiread', 'wikiarticle', 'wikijapan', 'wikisearch', 'rustblog', 'danluu', 'archforum', 'hnread', 'cnn', 'gutenberg']
facts, cost, ways, hidden = (get(n) or {} for n in ['facts', 'cost', 'ways', 'hidden'])
def need(n, kind):
    d = get(f'{n}.{kind}')
    return d and {'need': d['need'], 'why': {g: {k: str(v)[:160] for k, v in d['look'].get(g, {}).items() if k in ('step', 'why', 'alone')} for g in d['need']}, 'ways': d['variants']}
def fact(n):
    f = facts.get(n)
    return f and {k: f[k] for k in ('scripts', 'syntax', 'csp', 'hosts', 'kb', 'posts') if k in f}
def tries(n):
    d = get(f'{n}.breaks')
    if not d: return None
    t = {k: {x: (str(v[x])[:160] if x in ('failed', 'why') else v[x]) for x in ('ok', 'failed', 'why', 'lost', 'errors', 'first') if v.get(x) not in (None, [], False) or x == 'ok'} for k, v in d['tries'].items()}
    for k, v in t.items():
        if d['tries'][k].get('misses'): v['notRecorded'] = [m[:160] for m in d['tries'][k]['misses']]
    o = get(f'only34/{n}-only.breaks')
    if o: t['only the groups the tasks themselves need, and SVG elements by script'] = {x: v for x, v in next(iter(o['tries'].values())).items() if x in ('ok', 'failed', 'why', 'lost')}
    u = get(f'{n}-only.breaks')
    if u and 'the groups it was not seen to use' in u['tries']: t['the groups it was not seen to use'] = {x: v for x, v in u['tries']['the groups it was not seen to use'].items() if x in ('ok', 'failed', 'why', 'lost')}
    return {'withScripts': {k: d['full'].get(k) for k in ('ok', 'done', 'hosts', 'requests')}, 'withoutScripts': {'ok': d['off']['ok'], 'failed': d['off'].get('failed')}, 'wordsHiddenByScripts': d['hiddenByScripts'], 'used': d['used'], 'tries': t}
res = {'made': '2027-01-02', 'browser': 'Edge 159, headless, Windows 11', 'scriptTasks': {}, 'earlierTasks': {}, 'notes': ['eval and new Function counts as used everywhere because the programs themselves use it', 'CustomEvent and new Event is for a floating button of Wikipedia at 150% (see wikipediaButtonAt150) and is left out of sameWords; navigation API was listed for that way only because of replays that failed at sort with everything present', 'the earlier tasks were not done with the keyboard alone'], 'totals': {'stepsOnly': get('set.bare'), 'sameWords': [g for g in get('set.need') if g not in ('navigation API', 'CustomEvent and new Event')], 'earlierTasksAdd': {'SVG elements by script': 'wikisearch'}}, 'membersOfTheNewGroups': get('members'), 'wikipediaButtonAt150': get('button'), 'wikipediaAt150WithOnlyTheNeeded': get('wikisort-zoom.onlyneeded')}
for n in SCRIPT + ['crateslater']:
    res['scriptTasks'][n] = {k: v for k, v in {'sameWords': need(n, 'need'), 'stepsOnly': need(n, 'bare'), 'eachAloneAndOnlyThose': get(f'{n}.confirm'), 'facts': fact(n), 'cost': cost.get(n), 'use': ways.get(n)}.items() if v}
res['scriptTasks']['crates']['filesThatFail'] = get('crates.files')
for n in EARLIER:
    res['earlierTasks'][n] = {k: v for k, v in {'mouse': tries(n), 'zoom': tries(n + '-zoom'), 'facts': fact(n), 'cost': cost.get(n), 'use': {k: v for k, v in (ways.get(n) or {}).items() if k != 'keys'}, 'wordsMissingWhenHalfRun': hidden.get(n)}.items() if v}
# Wikipedia's scripts send where the computer is; that stays out.
text = re.sub(r'(country|region|countryCode|regionCode|geo|people(?:\[\]|%5B%5D))=[A-Za-z0-9_.%:-]*', r'\1=(left out)', json.dumps(res, ensure_ascii=False, indent=1))
open(sys.argv[1], 'w', encoding='utf8', newline='\n').write(text); print(os.path.getsize(sys.argv[1]))
