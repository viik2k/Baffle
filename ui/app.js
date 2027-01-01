const { invoke, convertFileSrc } = window.__TAURI__.core
const appWindow = window.__TAURI__.window.getCurrentWindow()
const $ = (sel, from = document) => from.querySelector(sel)
const calm = matchMedia('(prefers-reduced-motion: reduce)')
const SPRING = getComputedStyle(document.documentElement).getPropertyValue('--spring')

const CATS = { tracks: 'Tracks', bikes: 'Bikes', paints: 'Paints', rider: 'Rider gear', tyres: 'Tyres', misc: 'Other', plugins: 'Plugins' }
const SORTS = {
  name: ['Name', (a, b) => a.label.localeCompare(b.label, undefined, { numeric: true })],
  added: ['Newest', (a, b) => b.added - a.added],
  size: ['Largest', (a, b) => b.size - a.size],
}
let games = []
const view = { game: localStorage.game ?? '', cat: 'all', find: '', sort: localStorage.sort in SORTS ? localStorage.sort : 'name' }
const current = () => games.find(g => g.id === view.game)

/** Builds an element. File names end up in here, so text is only ever set as text. */
function el(tag, props = {}, ...kids) {
  const [name, ...classes] = tag.split('.')
  const node = document.createElement(name || 'div')
  if (classes.length) node.className = classes.join(' ')
  for (const [k, v] of Object.entries(props)) k in node ? node[k] = v : node.setAttribute(k, v)
  node.append(...kids.flat().filter(k => k != null && k !== false))
  return node
}
function icon(id) {
  const ns = 'http://www.w3.org/2000/svg'
  const svg = document.createElementNS(ns, 'svg'), use = document.createElementNS(ns, 'use')
  use.setAttribute('href', `#i-${id}`)
  svg.append(use)
  return svg
}

// ---------------------------------------------------------------- what a mod is called

// Plate and number colours.
const BRANDS = {
  ktm: ['#ff6a00', '#17171b'], husqvarna: ['#f3f3ef', '#1c2f56'], husky: ['#f3f3ef', '#1c2f56'], gasgas: ['#cb1230', '#fff'],
  honda: ['#d9111f', '#fff'], hrc: ['#d9111f', '#fff'], yamaha: ['#1238a8', '#fff'], kawasaki: ['#58b012', '#10210a'],
  suzuki: ['#ffd60a', '#10307c'], tm: ['#1a7fd0', '#fff'], fantic: ['#8f1220', '#fff'], beta: ['#e8e6e0', '#c11420'],
  triumph: ['#101114', '#e9e6df'], stark: ['#b9c0c4', '#14171a'], alta: ['#d6f04a', '#1a1d0c'], sherco: ['#1450c8', '#ffe600'],
  ducati: ['#c8102e', '#fff'], aprilia: ['#15151a', '#ff3040'], bmw: ['#e9ecef', '#0a62b0'], mv: ['#c0c4c8', '#a3121c'],
}

function describe(m) {
  let raw = m.name
  const oem = raw.match(/^(MX[123E])OEM[_ ](.+)$/i) // "MX1OEM_2023_KTM_450_SX-F"
  if (oem) raw = oem[2]
  const year = raw.match(/(?<![a-z\d])(?:19|20)\d\d(?![a-z\d])/i)?.[0]
  if (oem && year) raw = raw.replace(year, '')
  const label = m.title ?? raw.replace(/_+/g, ' ').trim()
  const words = label.toLowerCase().split(/[^a-z\d]+/)
  const brand = words.find(w => w in BRANDS)
  // Engine size: the first number that could be one and isn't the year.
  const cc = [...label.matchAll(/\d{2,4}/g)].map(n => n[0]).find(n => n >= 49 && n < 1500 && n !== year)
  const rest = label.split(/[^A-Za-z\d]+/).filter(w => w && w.toLowerCase() !== brand)
  const short = rest[0]?.length <= 4 ? rest[0] : rest.slice(0, 3).map(w => w[0]).join('')
  return Object.assign(m, { label, brand, year: oem && year, cls: oem?.[1].toUpperCase(), plate: cc ?? short?.toUpperCase() ?? '?' })
}

function size(bytes) {
  if (bytes < 1e6) return `${Math.max(1, Math.round(bytes / 1e3))} KB`
  return bytes < 1e9 ? `${Math.round(bytes / 1e6)} MB` : `${(bytes / 1e9).toFixed(1)} GB`
}
function length(text) {
  const m = parseFloat(text)
  return m > 0 ? `${(m / 1000).toFixed(1)} km` : null
}
const pretty = s => s.replace(/^(MX[123E])OEM_/i, '').replace(/_+/g, ' ')
const facts = m => (m.category === 'tracks' ? [length(m.length), m.author]
  : m.category === 'paints' ? [m.target && `for ${pretty(m.target)}`]
  : m.category === 'plugins' ? ['In the game folder']
  : m.category === 'rider' ? [m.rel.split('/')[1]] : [m.year, m.cls, m.author]).concat(size(m.size)).filter(Boolean).join(' · ')

function picture(m) {
  if (m.category === 'tracks') {
    const box = el('div.pic', {}, el('b', {}, m.label))
    if (m.pic) {
      const src = convertFileSrc(`thumb/${view.game}/${m.enabled ? 1 : 0}/${m.rel}`, 'art')
      box.append(el('img', { alt: '', loading: 'lazy', onload() { this.classList.add('ready') }, onerror() { this.remove() }, src }))
    }
    return box
  }
  if (m.category !== 'bikes') return el('div.plate', {}, icon(m.category))
  const plate = el('div.plate' + (m.plate.length > 3 ? '.long' : ''), {}, m.plate)
  const [bg, digits] = BRANDS[m.brand] ?? ['#efede8', '#17171b']
  plate.style.setProperty('--plate', bg)
  plate.style.setProperty('--digits', digits)
  return plate
}

// ---------------------------------------------------------------- the list

const cards = new Map() // key -> { node, sig }

function card(m) {
  // A mod can exist switched on and off at once, if files were copied in by hand.
  const key = `${view.game}/${m.rel}${m.twin ? '#2' : ''}`
  const sig = JSON.stringify([m.size, m.added, m.label])
  let c = cards.get(key)
  if (c?.sig !== sig) {
    const box = el('input', { type: 'checkbox', role: 'switch' })
    const node = el('article.mod', {},
      el('button.open', { ariaLabel: `${m.label}, details` }), picture(m),
      // The heading over a paint already says what it's for.
      el('div.text', {}, el('h3', { title: m.label }, m.label), el('p', {}, m.category === 'paints' ? size(m.size) : facts(m))), el('label.switch', {}, box))
    c = { node, sig, box }
    cards.set(key, c)
  }
  c.node.onclick = e => { if (e.target.matches('.open')) details(m, c) }
  c.box.onchange = () => toggle(m, c.box.checked)
  c.box.checked = m.enabled
  c.box.ariaLabel = `${m.label} on`
  c.node.classList.toggle('off', !m.enabled)
  m.card = c
  return c.node
}

function render({ entrance = false } = {}) {
  const g = current()
  if (!g) return
  if (!g.mods.some(m => m.category === view.cat)) view.cat = 'all' // the last one of its kind is gone
  const shown = listed(g).sort(SORTS[view.sort][1])

  const before = new Map([...document.querySelectorAll('.mod')].map(n => [n, n.getBoundingClientRect()]))
  const sections = Object.entries(CATS).map(([cat, title]) => {
    const mods = shown.filter(m => m.category === cat)
    return mods.length && el('section', {},
      view.cat === 'all' && el('h2', {}, title, el('small', {}, String(mods.length))),
      cat === 'paints' ? paintGroups(g, mods) : grid(cat, mods))
  }).filter(Boolean)
  const focused = document.activeElement
  $('#list').replaceChildren(...(sections.length ? sections : [empty(g)]))
  if (focused.isConnected && focused !== document.activeElement) focused.focus({ preventScroll: true })
  move(before, entrance)
  chrome(g)
}

const grid = (cat, mods) => el('div.grid' + (cat === 'tracks' ? '.tracks' : ''), {}, mods.map(card))

/** Paints go under the bike, helmet or rider they're for. Bikes come first. */
function paintGroups(g, paints) {
  // "bikes/KTM/paints/red.pnt" is for "bikes/KTM", which can also be "bikes/KTM.pkz".
  const owner = rel => rel.split('/').slice(0, -2).join('/').toLowerCase()
  const labels = new Map(g.mods.filter(m => m.category !== 'paints').map(m => [m.rel.replace(/\.pkz$/i, '').toLowerCase(), m.label]))
  const groups = new Map()
  for (const m of paints) groups.set(owner(m.rel), [...groups.get(owner(m.rel)) ?? [], m])
  // The game's own bikes aren't in the list, so those go by their folder's name.
  const name = ([key, [first]]) => labels.get(key) ?? (first.target ? pretty(first.target) : 'Others')
  const isBike = ([key]) => key.startsWith('bikes/')
  return [...groups]
    .sort((a, b) => isBike(b) - isBike(a) || name(a).localeCompare(name(b), undefined, { numeric: true }))
    .flatMap(group => [el('h3.owner', {}, name(group)), grid('paints', group[1])])
}

/** Cards that stay glide to their new place, new ones rise in. */
function move(before, entrance) {
  if (calm.matches) return
  const nodes = [...document.querySelectorAll('.mod, .empty')]
  const jobs = []
  let fresh = 0
  for (const node of nodes) {
    const to = node.getBoundingClientRect(), from = !entrance && before.get(node)
    const near = r => r.bottom > -200 && r.top < innerHeight + 200
    if (!near(to) && !(from && near(from))) continue // off screen, nobody sees it
    if (!from) jobs.push([node, { opacity: [0, 1], translate: ['0 18px', '0 0'] }, { delay: Math.min(fresh++ * 14, 260), duration: 460 }])
    else if (from.x !== to.x || from.y !== to.y) jobs.push([node, { translate: [`${from.x - to.x}px ${from.y - to.y}px`, '0 0'] }, { duration: 520 }])
  }
  for (const [node, frames, time] of jobs) node.animate(frames, { easing: SPRING, fill: 'backwards', ...time })
}

function empty(g) {
  const pick = el('button', { onclick: () => pickFolder(false) }, 'Choose folder')
  const say = (title, text, ...buttons) => el('div.empty', {}, el('h2', {}, title), el('p', {}, text), el('div', {}, buttons))
  if (!g.folder && g.installed) {
    return say(`${g.name} hasn't run yet`, 'It makes its mods folder the first time it starts. Play it once, then come back here.',
      pick, el('button.main', { onclick: () => open('play') }, `Play ${g.name}`))
  }
  if (!g.folder) {
    return say(`${g.name} isn't installed`, 'Install it with Steam, or choose the mods folder if you keep the game somewhere else.',
      pick, el('button.main', { onclick: () => open('store') }, 'Install with Steam'))
  }
  if (view.find) return say('No match', `Nothing called “${view.find}” in ${view.cat === 'all' ? 'your mods' : CATS[view.cat].toLowerCase()}.`)
  return say('No mods yet', me.game_mode ? 'Download some in Desktop Mode, then press Add mods.' : 'Drop a mod anywhere in this window, zipped or not. If you have mods somewhere else already, import them.',
    el('button', { onclick: () => importSheet() }, 'Import mods'), el('button.main', { onclick: addSheet }, 'Add mods'))
}

/** Everything around the list: game art, tabs, counts, the Play button. */
function chrome(g) {
  document.documentElement.dataset.game = g.id
  for (const img of $('#art').children) img.classList.toggle('on', img.dataset.game === g.id)
  mark($('#games'), g.id)

  const off = g.mods.filter(m => !m.enabled).length
  const total = g.mods.reduce((n, m) => n + (m.category === 'paints' ? 0 : m.size), 0)
  $('#summary').textContent = !g.mods.length ? '' : [
    `${g.mods.length} mod${g.mods.length === 1 ? '' : 's'}`, g.mods.length && size(total), off && `${off} off`,
  ].filter(Boolean).join(', ') + (g.installed ? '' : `. ${g.name} itself isn't installed on this ${here()}.`)

  const play = $('#play')
  play.replaceChildren(icon(g.installed ? 'play' : 'steam'), g.installed ? 'Play' : 'Install game')
  play.onclick = () => open(g.installed ? 'play' : 'store')
  $('#add').disabled = !g.folder

  const count = c => g.mods.filter(m => c === 'all' || m.category === c).length
  const tabs = Object.entries({ all: 'All', ...CATS }).filter(([c]) => c === 'all' || count(c))
  const wanted = tabs.map(([c]) => c + count(c)).join()
  if ($('#tabs').dataset.now !== wanted) {
    $('#tabs').dataset.now = wanted
    $('#tabs').replaceChildren($('#tabs .pill'), ...tabs.map(([c, title]) =>
      el('button', { 'data-id': c, onclick() { view.cat = c; $('#scroller').scrollTo({ top: Math.min($('#scroller').scrollTop, 176) }); render() } }, title, el('small', {}, String(count(c))))))
  }
  $('#tools').hidden = !g.mods.length
  mark($('#tabs'), view.cat)
  $('#sort span').textContent = SORTS[view.sort][0]
  $('#sort').ariaLabel = `Sorted by ${SORTS[view.sort][0].toLowerCase()}, change`
}

/** Presses the right button in a row and slides the marker under it. */
function mark(row, id) {
  for (const b of row.querySelectorAll('button')) {
    const on = b.dataset.id === id
    b.ariaPressed = on
    if (on) {
      row.style.setProperty('--x', `${b.offsetLeft}px`)
      row.style.setProperty('--w', `${b.offsetWidth}px`)
    }
  }
}

function show(id) {
  if (id === view.game || !games.some(g => g.id === id)) return
  Object.assign(view, { game: id, cat: 'all', find: '' })
  localStorage.game = id
  $('#find input').value = ''
  $('#scroller').scrollTo({ top: 0 })
  render({ entrance: true })
}

// ---------------------------------------------------------------- doing things

let loads = 0
async function load(opts) {
  const turn = ++loads
  const next = await invoke('status')
  if (turn !== loads) return // a newer one is on its way
  for (const g of next) {
    const seen = new Set()
    for (const m of g.mods) { describe(m); m.twin = seen.has(m.rel); seen.add(m.rel) }
  }
  const same = JSON.stringify(next) === JSON.stringify(games, (k, v) => k === 'card' ? undefined : v)
  // Keep the objects an open sheet or a running toggle still holds.
  const known = new Map(games.flatMap(g => g.mods.map(m => [`${g.id}/${m.rel}/${m.twin}`, m])))
  for (const g of next) g.mods = g.mods.map(m => Object.assign(known.get(`${g.id}/${m.rel}/${m.twin}`) ?? {}, m))
  games = next
  if (!current()) view.game = (games.find(g => g.mods.length) ?? games[0]).id
  if (!same || opts) render(opts)
}

const open = (what, enabled = true) => invoke('open', { game: view.game, what, enabled }).catch(e => oops(e))

async function toggle(m, on) {
  const set = v => { m.enabled = v; m.card.box.checked = v; m.card.node.classList.toggle('off', !v); chrome(current()) }
  loads++ // a listing from before this change would flip it back
  set(on)
  m.card.box.disabled = true
  try {
    await invoke('set_enabled', { game: view.game, rel: m.rel, enable: on })
  } catch (e) {
    set(!on)
    oops(e)
  }
  m.card.box.disabled = false
  // The paints in a bike's folder went along.
  if (current().mods.some(p => p.rel.startsWith(m.rel + '/'))) await load().catch(oops)
}

/** What the filter and the search leave in the list. */
function listed(g) {
  const words = view.find.toLowerCase().split(/\s+/).filter(Boolean)
  const hit = m => words.every(w => `${m.label} ${m.rel} ${m.author ?? ''} ${m.location ?? ''}`.toLowerCase().includes(w))
  return g.mods.filter(m => hit(m) && (view.cat === 'all' || m.category === view.cat))
}

/** What a mod is called in a set. A plugin copied in by hand goes by its file until it's switched off. */
const keyOf = m => m.category === 'plugins' ? `game:${m.name}` : m.rel
const whatsOn = g => new Map(g.mods.filter(m => !m.twin).map(m => [keyOf(m), m.enabled]))
const wrongIn = (g, want, enable) => g.mods.filter(m => !m.twin && m.enabled !== enable && want.get(keyOf(m)) === enable)

/** Switches many mods and lists them again. Returns what went wrong. */
async function switchMods(game, mods, enable) {
  if (!mods.length) return []
  loads++ // a listing from before this change would flip them back
  const errors = await invoke('set_all', { game, rels: mods.map(m => m.rel), enable })
  await load({})
  return errors
}

/** Makes on and off what `want` says. Mods it doesn't know stay how they are. */
async function putBack(game, want) {
  const errors = new Set()
  // A bike takes its paints along, both ways, so the ones that should be on without it go last.
  for (const enable of [true, false, true]) {
    for (const e of await switchMods(game, wrongIn(games.find(g => g.id === game), want, enable), enable)) errors.add(e)
  }
  return [...errors]
}

/** Runs a change to many mods, with a way back to how it was. `said` gets the errors. */
async function switchMany(title, change, said) {
  const game = view.game, before = whatsOn(current()), job = notice()
  const busy = title => job.set({ kind: 'busy', icon: 'misc', title })
  const go = async (change, said, undo) => {
    try {
      const errors = await change(game)
      if (errors.length) notice().set({ kind: 'bad', title: `${plural(errors.length, 'mod')} couldn't be switched`, text: errors.join('\n') })
      job.set({ kind: 'good', slow: true, undo, ...said(errors) })
    } catch (e) { job.close(); oops(e) }
  }
  busy(title)
  await go(change, said, () => { busy('Switching them back'); go(game => putBack(game, before), () => ({ title: 'Everything is back how it was' })) })
}

/** Switches everything in the list on or off. */
function toggleAll(on) {
  const mods = listed(current()).filter(m => m.enabled !== on && !m.twin), word = on ? 'on' : 'off'
  return switchMany(`Switching ${plural(mods.length, 'mod')} ${word}`, game => switchMods(game, mods, on),
    errors => ({ title: `Switched ${plural(mods.length - errors.length, 'mod')} ${word}` }))
}

// ---------------------------------------------------------------- doubles

const doublesSheet = () => question(done => {
  const g = current(), rows = el('div.rows', {}, el('p.row', {}, 'Looking'))
  invoke('doubles', { game: g.id }).then(({ twice, orphans, unsure }) => {
    const mods = list => list.map(e => g.mods.find(m => m.rel === e.rel && m.enabled === e.enabled)).filter(Boolean)
    const total = list => list.reduce((n, m) => n + m.size, 0)
    const group = (title, list, about) => [el('h3', {}, title), about && el('p', {}, about), ...list.map(m => doubleRow(g, m))]
    const copies = twice.map(mods).filter(list => list.length > 1), paints = mods(orphans)
    const found = [
      ...copies.flatMap(list => group(`${list[0].label}, ${list.length} times`, list,
        `Keeping one frees up to ${size(total(list) - Math.min(...list.map(m => m.size)))}.`)),
      ...paints.length ? group(`Paints without their bike, ${size(total(paints))}`, paints,
        unsure && 'Baffle can\'t read the game\'s own bikes, so some of these may be for one of those.') : [],
    ]
    rows.replaceChildren(...found.length ? found.filter(Boolean) : [el('p.row', {}, 'Nothing is there twice, and every paint has its bike.')])
  }, e => { done(null); oops(e) })
  return [
    el('h2', {}, 'Doubles'),
    el('p', {}, 'Two mods with the same name can still be different ones, so have a look before you remove any.'),
    rows,
    el('footer', {}, el('button.quiet', { onclick: () => done(null) }, 'Close')),
  ]
})

/** A mod with a button that moves it to the trash. Undo is in the row, where a notice can't be reached. */
function doubleRow(g, m) {
  const what = { game: g.id, rel: m.rel, enabled: m.enabled }
  // A bike's folder takes the paints in it along.
  const inside = g.mods.filter(p => p.rel.startsWith(m.rel + '/')).length
  const where = [m.rel, !m.enabled && 'off', size(m.size), inside && `takes ${plural(inside, 'paint')} with it`].filter(Boolean).join(' · ')
  const about = el('small', { title: where }, where), row = el('div.row', {}, el('span', {}, el('b', { title: m.label }, m.label), about))
  const button = (props, ...kids) => {
    row.querySelector('button')?.remove()
    row.append(el('button' + (kids[0] instanceof Node ? '.icon' : ''), props, ...kids))
  }
  const change = async (command, then) => {
    row.querySelector('button').disabled = true
    try { then(await invoke(command, what)); await load(); autoSync(true) }
    catch (e) { about.textContent = e; row.querySelector('button')?.remove() }
  }
  const present = () => {
    about.textContent = where
    button({ ariaLabel: `Move ${m.rel} to the trash`, onclick: () => change('remove', gone) }, icon('trash'))
  }
  const gone = undoable => {
    about.textContent = 'In the trash'
    if (undoable) button({ onclick: () => change('restore', present) }, 'Undo')
    else row.querySelector('button').remove()
  }
  present()
  return row
}

// ---------------------------------------------------------------- mod sets

/** A game's sets, as [{ name, mods: { key: on or off } }] by name. */
const setsOf = id => Object.entries(games.find(g => g.id === id).sets)
  .map(([name, mods]) => ({ name, mods }))
  .sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }))

/** Saves a set, or with no `mods` deletes it. */
async function keepSet(id, name, mods = null) {
  await invoke('save_set', { game: id, name, mods })
  await load()
  autoSync(true)
}

/** Sets used to be kept by the web view, where a sync can't get at them. Moves them over once. */
async function moveSets() {
  for (const [game, sets] of Object.entries(JSON.parse(localStorage.sets ?? '{}'))) {
    for (const { name, mods } of sets) await invoke('save_set', { game, name, mods })
  }
  delete localStorage.sets
}
const isOn = (g, want) => ![true, false].some(on => wrongIn(g, want, on).length)

function useSet({ name, mods }) {
  const g = current(), want = new Map(Object.entries(mods)), have = whatsOn(g)
  const gone = [...want].filter(([key, on]) => on && !have.has(key)).length
  const text = gone ? `${plural(gone, 'mod')} in it ${gone === 1 ? 'is' : 'are'} no longer here` : ''
  if (isOn(g, want)) return notice().set({ kind: 'good', title: `“${name}” is on already`, text })
  return switchMany(`Switching to “${name}”`, game => putBack(game, want), () => ({ title: `“${name}” is on`, text }))
}

const setsSheet = () => question(done => {
  const g = current(), rows = el('div.rows')
  const input = el('input', { type: 'text', maxLength: 30, placeholder: 'Name, like Race night', ariaLabel: 'Name of the set', spellcheck: false, oninput: () => label() })
  const save = el('button', { type: 'submit' })
  const label = () => { save.textContent = setsOf(g.id).some(s => s.name === input.value.trim()) ? 'Replace' : 'Save' }
  const form = el('form.field', { async onsubmit(e) {
    e.preventDefault()
    const name = input.value.trim(), mods = Object.fromEntries(whatsOn(g))
    if (!name) return input.focus()
    try { await keepSet(g.id, name, mods) } catch (e) { return oops(e) }
    done(null)
    notice().set({ kind: 'good', title: `Saved “${name}”`, text: `Press ⋯ to switch to it. ${plural(Object.values(mods).filter(Boolean).length, 'mod')} on.` })
  } }, input, save)
  const draw = () => {
    rows.replaceChildren(...setsOf(g.id).map(s => {
      const states = Object.values(s.mods), on = states.filter(Boolean).length
      return el('div.row', {},
        el('span', {}, el('b', { title: s.name }, s.name), el('small', {}, [`${on} on, ${states.length - on} off`, isOn(g, new Map(Object.entries(s.mods))) && 'On now'].filter(Boolean).join(' · '))),
        el('button', { ariaLabel: `Use ${s.name}`, onclick: () => { done(null); useSet(s) } }, 'Use'),
        el('button.icon', { ariaLabel: `Delete ${s.name}`, async onclick() {
          try { await keepSet(g.id, s.name) } catch (e) { return oops(e) }
          draw()
          input.focus()
          const job = notice()
          job.set({ kind: 'good', slow: true, title: `Deleted “${s.name}”`, undo() { keepSet(g.id, s.name, s.mods).then(() => { draw(); job.close() }, oops) } })
        } }, icon('trash')))
    }))
    label()
  }
  draw()
  return [
    el('h2', {}, 'Mod sets'),
    el('p', {}, 'A set remembers which mods are on and which are off, so you can switch between them in one go. Mods you add later stay how they are.'),
    rows, el('h3', {}, 'Save what\'s on now'), form,
    el('footer', {}, el('button.quiet', { onclick: () => done(null) }, 'Close')),
  ]
})

/** The mods folder, or with `own` the one the game is installed in. */
async function pickFolder(reset, own = false, game = view.game) {
  try {
    if (!await invoke('pick_folder', { game, reset, own })) return false
    await load({ entrance: true })
    return true
  } catch (e) { oops(e) }
  return false
}

const WAITING = 'Waiting for your answer'
let run = null // the install that's going. Files added meanwhile join it.
/** With `keep`, a file with mods that are here already is left out instead of asked about. */
function install(paths, game = current(), keep = false) {
  if (!game.folder) return notice().set({ kind: 'bad', title: `${game.name} has no mods folder yet`, text: 'Start the game once so it can make one.' })
  const files = paths.map(path => ({ game, keep, path: path.path ?? path, id: path.id }))
  if (run) { run.files.push(...files); run.tell() } else if (files.length) installAll(files)
}

async function installAll(files) {
  const job = notice(), added = new Set(), names = [], errors = [], had = []
  let n = 0, title = 'Installing', replaced = 0, launch
  const notes = []
  const name = () => files[n].path.split(/[\\/]/).pop()
  const tell = (now = title) => job.set({ kind: 'busy', icon: 'misc', title: title = now, text: name(), share: files.length > 1 && `${n + 1}/${files.length}`, done: title === WAITING ? 0 : null })
  run = { files, tell }
  for (; n < files.length; n++) {
    try {
      const out = await installOne(files[n], tell)
      if (!out) continue // they chose not to
      if (out.had) { had.push(name()); continue }
      names.push(name())
      replaced += out.replaced
      if (out.note) notes.push(out.note)
      launch ??= out.launch
      if (files[n].id) remember(files[n].id)
      show(files[n].game.id)
      await load()
      for (const m of current().mods.filter(m => m.enabled && out.installed.some(f => f === m.rel || f.startsWith(m.rel + '/')))) {
        added.add(m)
        const node = m.card?.node
        if (node) { node.classList.remove('new'); void node.offsetWidth; node.classList.add('new') }
      }
    } catch (e) { errors.push(files.length > 1 ? `${name()}: ${e}` : e) }
  }
  run = null

  if (had.length) notes.push(`Left out ${some(had)}, with mods you have already`)
  if (names.length) {
    const paints = [...added].filter(m => m.category === 'paints'), mods = [...added].filter(m => m.category !== 'paints')
    const main = mods.length ? mods : paints, only = main.length === 1 && main[0]
    const what = only ? only.label : main.length ? `${main.length} ${mods.length ? 'mods' : 'paints'}` : some(names)
    const extra = mods.length && paints.length && `${paints.length} paint${paints.length === 1 ? '' : 's'}`
    const text = [[only ? facts(only) : some(main.map(m => m.label)), extra].filter(Boolean).join(' · '), ...notes].filter(Boolean).join('\n')
    job.set({ kind: 'good', slow: notes.length > 0, title: `${replaced === names.length ? 'Replaced' : 'Installed'} ${what}`, text })
  }
  if (errors.length) (names.length ? notice() : job).set({ kind: 'bad', title: `${errors.length === 1 ? 'One file' : `${errors.length} files`} didn't install`, text: errors.join('\n') })
  else if (!names.length) had.length ? job.set({ kind: 'good', slow: true, title: 'Nothing new to install', text: notes.join('\n') }) : job.close()
  lookForNew()
  autoSync(true)
  if (launch) askLaunch(launch)
}

/** Resolves with what the backend did, or null if a question was cancelled. */
async function installOne({ game, path, keep }, tell) {
  const answers = { variants: [] }
  for (;;) {
    tell(answers.replace ? 'Replacing' : 'Installing')
    const out = await invoke('install', { game: game.id, path, answers })
    if (!out.ask && !out.conflicts.length) return { ...out, replaced: !!answers.replace }
    if (keep && !out.ask) { invoke('forget_unpacked'); return { had: true } }
    if (out.ask?.kind === 'package' && run.same) { answers.package = run.same; continue }
    tell(WAITING)
    const kind = out.ask?.kind ?? 'replace'
    const ask = { replace: () => askReplace(game.id, out.conflicts, out.twins), variant: () => askVariant(out.ask), game: () => askGame(game) }[kind] ?? (() => askWhere(out.ask, game))
    const answer = await ask()
    if (answer == null) { invoke('forget_unpacked'); return null }
    if (kind === 'variant') answers.variants.push(answer)
    else if (answer === 'both') answers.keep_both = true
    else if (kind !== 'game') answers[kind] = answer
  }
}

// ---------------------------------------------------------------- messages

const BADGES = { good: 'check', bad: 'alert' }

/**
 * A message at the bottom of the window. `set` changes it in place, so a job keeps the same one from
 * start to finish. Kinds: `busy` stays, `good` leaves by itself, `bad` waits until it's dismissed.
 * `share` is the short figure on the right, `done` how full the bar is (0 to 1) when that's known.
 * `stop` gives a busy one a button that calls it, `undo` a good one.
 */
function notice() {
  const box = $('#notices'), badge = el('span.badge'), title = el('b'), text = el('small'), share = el('span.share', { ariaHidden: 'true' })
  const undo = el('button', { hidden: true, onclick: () => now.undo() }, 'Undo')
  const node = el('div.notice', {}, badge, el('div', {}, title, text), share, undo, el('button.icon', { ariaLabel: 'Dismiss', onclick: () => now.stop ? now.stop() : close() }, icon('x')), el('i.bar'))
  let now = {}, timer
  const wait = () => { clearTimeout(timer); if (now.kind === 'good') timer = setTimeout(close, now.slow ? 14000 : 4500) }
  node.onpointerenter = () => clearTimeout(timer)
  node.onpointerleave = wait

  function set(next) {
    restack(() => {
      // Only what changed, or a screen reader starts over at every percent.
      for (const [part, value] of [[title, next.title], [text, next.text], [share, next.share]]) {
        if (part.textContent !== String(value || '')) part.textContent = value || ''
      }
      node.style.setProperty('--done', next.done ?? 1)
      node.classList.toggle('known', next.done != null)
      node.classList.toggle('stoppable', !!(next.stop || next.undo))
      undo.hidden = !next.undo
      if (next.kind === now.kind) return
      node.classList.remove(now.kind)
      node.classList.add(next.kind)
      badge.replaceChildren(icon(next.icon ?? BADGES[next.kind]))
      if (now.kind) badge.animate({ scale: [.6, 1] }, spring(500))
    })
    if (!now.kind) enter()
    if (next.kind !== now.kind) {
      // New work clears what's finished. Errors stay, but only the last three.
      const old = next.kind === 'busy' ? box.querySelectorAll('.good') : [...box.querySelectorAll('.bad:not([inert])')].slice(0, -3)
      for (const n of old) $('button.icon', n).click()
    }
    now = next
    wait()
  }
  function enter() {
    restack(() => box.append(node))
    if ($('dialog[open]')) { box.hidePopover(); box.showPopover() } // a dialog covers it, unless it opens later
    node.animate({ opacity: [0, 1], translate: ['0 28px', '0 0'], scale: [.96, 1] }, spring(520))
  }
  function close() {
    clearTimeout(timer)
    node.inert = true
    node.animate({ opacity: 0, translate: '0 14px', scale: .97 }, { duration: calm.matches ? 0 : 170, easing: 'ease-in', fill: 'forwards' })
      .finished.then(() => restack(() => node.remove()))
  }
  return { set, close }
}
const oops = e => notice().set({ kind: 'bad', title: String(e) })
const spring = ms => ({ duration: calm.matches ? 0 : ms, easing: SPRING })

/** Makes a change to the messages and glides the others to their new places. */
function restack(change) {
  const before = [...$('#notices').children].map(n => [n, n.getBoundingClientRect().bottom])
  change()
  for (const [n, y] of before) {
    const by = y - n.getBoundingClientRect().bottom
    if (n.isConnected && by) n.animate({ translate: [`0 ${by}px`, '0 0'] }, spring(420))
  }
}

// ---------------------------------------------------------------- sheets

function details(m, c) {
  const sheet = $('#sheet')
  const box = el('input', { type: 'checkbox', role: 'switch', checked: m.enabled, ariaLabel: 'On', async onchange() { await toggle(m, box.checked); box.checked = m.enabled } })
  const rows = {
    Author: m.author, Length: length(m.length), Location: m.location, Year: m.year, Class: m.cls,
    For: m.target && pretty(m.target), Size: size(m.size),
    Added: new Date(m.added * 1000).toLocaleDateString(undefined, { dateStyle: 'medium' }), File: m.path ?? m.rel,
  }
  const fill = () => {
    sheet.replaceChildren(...[
      el('div.art', {}, picture(m)),
      el('h2', {}, m.label),
      el('label.state', {}, m.category === 'bikes' || m.category === 'tracks' ? 'Load in game' : 'Use in game', el('span.switch', {}, box)),
      el('dl', {}, Object.entries(rows).filter(([, v]) => v).flatMap(([k, v]) => [el('dt', {}, k), el('dd', {}, v)])),
      m.launch && el('button', { onclick: () => askLaunch(m.launch) }, 'Launch option for Steam'),
      el('footer', {},
        el('button', { onclick: () => open(m.rel, m.enabled) }, icon('folder'), 'Show file'),
        el('button', { onclick: () => remove(m) }, icon('trash'), 'Move to trash'))].filter(Boolean))
    sheet.showModal()
  }
  // The card's plate or photo grows into the sheet. Not on Linux: WebKitGTK 2.50 crashes on it when
  // its DMA-BUF renderer is off, which people do to get around NVIDIA trouble.
  const art = $('.plate, .pic', c.node)
  if (!document.startViewTransition || calm.matches || navigator.platform.startsWith('Linux')) return fill()
  art.style.viewTransitionName = 'art'
  document.startViewTransition(() => { art.style.viewTransitionName = ''; fill() })
}

async function remove(m) {
  const { label } = m, what = { game: view.game, rel: m.rel, enabled: m.enabled }
  try {
    const undoable = await invoke('remove', what), job = notice()
    $('#sheet').close()
    const undo = async () => {
      job.set({ kind: 'busy', icon: 'trash', title: `Bringing back ${label}` })
      try {
        await invoke('restore', what)
        await load()
        job.set({ kind: 'good', title: `${label} is back` })
        autoSync(true)
      } catch (e) { job.close(); oops(e) }
    }
    job.set({ kind: 'good', icon: 'trash', slow: undoable, title: `${label} is in the trash`, undo: undoable && undo })
    await load()
    autoSync(true)
  } catch (e) { oops(e) }
}

/** Shows the question sheet. Resolves with whatever `done` is called with, or null when closed. */
async function question(build) {
  const sheet = $('#ask')
  while (sheet.open) await new Promise(r => sheet.addEventListener('close', r, { once: true })) // one at a time
  return new Promise(resolve => {
    // The event comes late: when another question follows at once, that one is open by then.
    sheet.onclose = () => { if (!sheet.open) resolve(null) }
    sheet.replaceChildren(...build(v => { resolve(v); sheet.close() }))
    sheet.showModal()
    $('[autofocus]', sheet)?.focus() // WebKit picks the first button
  })
}

const some = files => files.slice(0, 3).join(', ') + (files.length > 3 ? ` and ${files.length - 3} more` : '')

const PLACES = {
  'game:plugins': ['Plugins', 'Adds something to the game, in its plugins folder'],
  'game:': ['The game folder', 'Next to the game\'s .exe'],
  misc: ['Other', 'Dashes, stands, fonts and such'],
}

/** A list to choose one of. `rows` are [value, title, text]. */
function choose({ title, text, rows, ok, extra, more }) {
  return question(done => {
    const go = el('button.main', { disabled: true, onclick() { const to = $('input:checked', list)?.value; if (all.checked) more.then(to); done(to) } }, ok)
    const all = el('input', { type: 'checkbox', role: 'switch' })
    const list = el('div.rows', { onchange: () => go.disabled = false }, rows.map(([value, name, about]) =>
      el('label.row', {}, el('input', { type: 'radio', name: 'to', value }), el('span', {}, el('b', {}, name), about && el('small', {}, about)))))
    const find = el('input', { type: 'search', placeholder: 'Search', ariaLabel: 'Search', oninput() {
      for (const r of list.children) r.hidden = !r.textContent.toLowerCase().includes(this.value.toLowerCase())
    } })
    return [
      el('h2', {}, title), el('p', {}, text),
      rows.length > 12 && el('label.field', {}, icon('find'), find), list,
      more && el('label.state', {}, more.text, el('span.switch', {}, all)),
      el('footer', {}, el('button.quiet', { onclick: () => done(null) }, 'Cancel'), extra?.(done), rows.length > 0 && go),
    ].filter(Boolean)
  })
}

function askWhere({ kind, files, options, skip }, game) {
  const paint = kind === 'paint'
  const last = o => o.split('/').at(-1)
  const rows = options.map(o => {
    if (o in PLACES && kind === 'place') return [o, ...PLACES[o]]
    const parts = o.split('/')
    const title = paint ? pretty(parts.at(-2)) + (last(o) === 'paints' ? '' : ` ${last(o)}`) : last(o)[0].toUpperCase() + last(o).slice(1)
    return [o, title, o]
  })
  return choose({
    title: paint ? 'Which one is this paint for?' : kind === 'place' ? 'Where does this go?' : 'What is in this package?',
    text: paint && !options.length ? 'There are no bikes or gear to paint yet. Install the bike first.'
      : kind === 'place' ? `Baffle doesn't recognise ${some(files)}. The page you got it from should say which ${game.name} folder it goes in.`
      : `${some(files)} doesn't say. The page you got it from should.`,
    rows, ok: 'Install here',
    more: kind === 'package' && run?.files.length > 1 && { text: 'Same for the others that don\'t say', then: to => { run.same = to } },
    extra: done => skip && el('button', { onclick: () => done('') }, 'Leave it out'),
  })
}

const askVariant = ({ options }) => choose({
  title: 'Which version do you want?', text: 'There is more than one in it, and only one fits.',
  rows: options.map(o => [o, o.split('/').at(-1), o.includes('/') && o]), ok: 'Install this one',
})

/** A plugin goes where the game is, and that isn't always where Steam puts it. */
const askGame = game => question(done => [
  el('h2', {}, `Where is ${game.name} installed?`),
  el('p', {}, `This goes in the game's own folder, and Baffle can't find it. Choose the folder with ${game.name.replace(' ', '').toLowerCase()}.exe in it.`),
  el('footer', {}, el('button.quiet', { onclick: () => done(null) }, 'Cancel'),
    el('button.main', { autofocus: true, onclick: async () => { if (await pickFolder(false, true, game.id)) done(true) } }, 'Choose folder')),
])

/** Proton needs to be told about a .dll that a mod brings along. */
/** The Deck's web view may not have the clipboard API, or refuse it. */
async function copy(text) {
  try { return await navigator.clipboard.writeText(text) } catch {}
  const box = el('textarea', { value: text, style: 'user-select: text; -webkit-user-select: text' })
  $('#ask').append(box)
  box.select()
  const ok = document.execCommand('copy')
  box.remove()
  if (!ok) throw 'Couldn\'t copy it. Type it in Steam as it\'s shown here.'
}

const askLaunch = text => question(done => [
  el('h2', {}, 'One more step in Steam'),
  el('p', {}, 'Proton only loads this mod when Steam starts the game with a launch option. In your library, open the game\'s Properties and put this under Launch Options:'),
  el('p', {}, el('b', {}, text)),
  el('footer', {}, el('button.quiet', { onclick: () => done(null) }, 'Close'),
    el('button.main', { autofocus: true, onclick() { copy(text).then(() => { this.textContent = 'Copied' }, oops) } }, 'Copy')),
])

/** `twins` are tracks with the same name in another folder, which may be different ones. */
function askReplace(id, conflicts, twins) {
  const { mods } = games.find(g => g.id === id)
  const old = new Set(conflicts.map(c => mods.find(m => m.rel === c || c.startsWith(m.rel + '/') || m.rel.startsWith(c + '/')) ?? { label: c }))
  const one = old.size === 1
  return question(done => [
    el('h2', {}, !one ? `You already have ${old.size} of these` : twins.length ? 'You may have this one already' : 'You already have this one'),
    el('div.rows', {}, [...old].map(m => el('div.row', {}, el('span', {}, el('b', { title: m.label }, m.label),
      el('small', {}, !m.rel ? '' : twins.includes(m.rel) ? `In ${m.rel.split('/').slice(0, -1).join('/')} · ${facts(m)}` : facts(m)))))),
    el('p', {}, [twins.length > 0 && 'A track with the same name is in another folder. It may be a different one.',
      `Replacing moves the old ${one ? 'version' : 'versions'} to the trash.`].filter(Boolean).join(' ')),
    el('footer', {}, el('button.quiet', { onclick: () => done(null) }, twins.length ? 'Cancel' : `Keep the old ${one ? 'one' : 'ones'}`),
      twins.length > 0 && el('button', { onclick: () => done('both') }, 'Keep both'),
      el('button.main', { autofocus: true, onclick: () => done(true) }, 'Replace')),
  ])
}

// Downloads that have been installed, so they aren't offered as new.
const downloadId = f => `${f.name}/${f.size}/${f.added}`
const had = () => new Set(JSON.parse(localStorage.had ?? '[]'))
const remember = id => localStorage.had = JSON.stringify([...had().add(id)].slice(-500))

/** Puts a dot on Add mods when something was downloaded since the last look. */
async function lookForNew() {
  localStorage.since ??= localStorage.looked ??= Date.now()
  const known = had(), found = await invoke('downloads').catch(() => [])
  $('#add').classList.toggle('fresh', found.some(f => f.added * 1000 > localStorage.looked && !known.has(downloadId(f))))
}

async function addSheet() {
  const g = current()
  const rows = el('div.rows', {}, el('p.row', {}, 'Looking for downloads'))
  const all = el('button', { hidden: true })
  const picked = question(done => [
    el('h2', {}, `Add mods to ${g.name}`),
    el('p', {}, me.game_mode ? 'These are in your Downloads, on the desktop and on the SD card.' : 'Drop files anywhere in the window, or pick from here.'),
    rows,
    // Game Mode has no way to use a file window.
    el('footer', {}, ...me.game_mode ? [el('button.quiet', { onclick: () => done(null) }, 'Close'), all] : [
      el('button.quiet', { onclick: () => open('site') }, `Browse ${new URL(g.site).host}`), all,
      el('button.main', { autofocus: true, onclick: async () => { const f = await invoke('pick_files'); if (f.length) done(f) } }, 'Choose files')]),
  ])
  invoke('downloads').then(found => {
    const since = localStorage.since ?? 0, known = had()
    localStorage.looked = Date.now()
    $('#add').classList.remove('fresh')
    const put = files => { $('#ask').close(); install(files.map(f => ({ path: f.path, id: downloadId(f) }))) }
    const fresh = found.filter(f => f.added * 1000 > since && !known.has(downloadId(f)))
    rows.replaceChildren(...found.map(f => {
      const done = known.has(downloadId(f))
      return el('div.row', {},
        el('span', {}, el('b', { title: f.name }, f.name), el('small', {}, [fresh.includes(f) && 'New', done && 'Installed', size(f.size), new Date(f.added * 1000).toLocaleDateString(undefined, { dateStyle: 'medium' })].filter(Boolean).join(' · '))),
        el('button', { onclick: () => put([f]) }, done ? 'Again' : 'Install'))
    }))
    if (!found.length) rows.replaceChildren(el('p.row', {}, 'No mods in your Downloads folder.'))
    if (fresh.length > 1) Object.assign(all, { hidden: false, textContent: `Install ${fresh.length} new`, onclick: () => put(fresh) })
  }).catch(oops)
  const files = await picked
  if (files) install(files)
}

// ---------------------------------------------------------------- importing

/** What came along from other places, to choose from. `first` is when Baffle is new on this device. */
async function importSheet(first = false) {
  if (importing) return notice().set({ kind: 'bad', title: 'Baffle is importing already' })
  const found = [], rows = el('div.rows', {}, el('p.row', {}, `Looking for mods on this ${here()}`))
  const go = el('button.main', { onclick: () => finish(found.filter(f => f.on)) })
  let finish
  const nameOf = id => games.find(g => g.id === id).name
  const draw = () => {
    const n = found.reduce((sum, f) => sum + (f.on ? f.mods : 0), 0)
    go.disabled = !n
    go.textContent = n ? `Import ${n}` : 'Import'
  }
  const add = (more, chosen) => {
    for (const f of more) {
      const same = found.findIndex(o => String(o.paths) === String(f.paths))
      if (same >= 0) found.splice(same, 1)
      const ready = games.find(g => g.id === f.game).folder
      found.push(Object.assign(f, { on: !!ready && f.mods > 0 && (chosen || f.likely), ready }))
    }
    rows.replaceChildren(...found.map(f => {
      const facts = [nameOf(f.game), plural(f.mods, f.loose ? 'download' : 'mod'), size(f.size), f.had > 0 && `${f.had} here already`, f.moves && 'moved, not copied']
      return el('label.row', {}, el('input', { type: 'checkbox', checked: f.on, disabled: !f.ready || !f.mods, onchange() { f.on = this.checked; draw() } }),
        el('span', {}, el('b', { title: f.label }, f.label), el('small', {}, facts.filter(Boolean).join(' · ')),
          el('small', { title: f.paths.join('\n') }, f.ready ? f.paths[0] + (f.paths.length > 1 ? ` and ${f.paths.length - 1} more` : '') : `Play ${nameOf(f.game)} once first, so it can make its mods folder`)))
    }))
    if (!found.length) rows.replaceChildren(el('p.row', {}, me.game_mode ? 'Nothing found.' : `Nothing new found on this ${here()}. Choose the folder your mods are in, or the files you downloaded.`))
    draw()
  }
  const pick = async () => {
    try {
      const more = await invoke('pick_import', { game: view.game })
      if (!more) return
      add(more, true)
      if (!more.some(f => f.mods)) notice().set({ kind: 'good', title: 'You have all of those already' })
    } catch (e) { oops(e) }
  }
  const pickFiles = async () => { const files = await invoke('pick_files'); if (files.length) { finish(null); install(files) } }
  const inUse = games.filter(g => g.mods.length).map(g => `${plural(g.mods.length, 'mod')} for ${g.name}`).join(' and ')
  const chosen = question(done => {
    finish = done
    draw()
    return [
      el('h2', {}, first ? 'Welcome to Baffle' : 'Import mods'),
      first && inUse && el('p', {}, `Your ${inUse} are here already, because Baffle uses the game's own mods folder.`),
      el('p', {}, 'Bring in mods from another mod manager, another copy of the game, another drive or a backup. What you have already is left alone.'),
      rows,
      !me.game_mode && el('div.pair', {}, el('button', { onclick: pick }, icon('folder'), 'Choose a folder'), el('button', { onclick: pickFiles }, icon('misc'), 'Choose files')),
      el('footer', {}, el('button.quiet', { onclick: () => done(null) }, first ? 'Not now' : 'Close'), go),
    ].filter(Boolean)
  })
  invoke('find_imports').then(all => { add(all); if (!go.disabled) go.focus() }, oops)
  const wanted = await chosen
  if (wanted?.length) importAll(wanted)
}

let importing = false
async function importAll(wanted) {
  const folders = wanted.filter(f => !f.loose), out = { got: 0, had: 0, kept: [], errors: [] }
  if (folders.length) {
    const job = notice(), total = folders.reduce((sum, f) => sum + f.size, 0) || 1
    let before = 0, stopped = false, over = false
    const stop = () => { stopped = true; invoke('stop_import') }
    const tell = (name, done) => {
      if (over) return
      if (stopped) stop() // it was between two of them
      job.set({ kind: 'busy', icon: 'misc', title: stopped ? 'Stopping' : 'Importing mods', text: name, share: `${Math.floor((before + done) / total * 100)}%`, done: (before + done) / total, stop })
    }
    importing = true
    for (const f of folders) {
      if (stopped) break
      tell(f.label, 0)
      const progress = new window.__TAURI__.core.Channel()
      progress.onmessage = p => tell(p.name, p.done)
      try {
        const one = await invoke('import_mods', { game: f.game, paths: f.paths, progress })
        out.got += one.got
        out.had += one.had
        out.kept.push(...one.kept)
        out.errors.push(...one.errors)
      } catch (e) { out.errors.push(String(e)) }
      before += f.size
    }
    over = true
    importing = false
    if (folders.every(f => f.game === folders[0].game)) show(folders[0].game)
    await load().catch(oops)
    const text = [out.had && `${plural(out.had, 'mod')} ${out.had === 1 ? 'was' : 'were'} here already`, out.kept.length && `You have another version of ${some(out.kept)}, which stayed`, stopped && 'Stopped. Import again for the rest.'].filter(Boolean).join('\n')
    if (out.got || !out.errors.length) job.set({ kind: 'good', slow: !!text, title: out.got ? `Imported ${plural(out.got, 'mod')}` : 'Nothing was imported', text })
    if (out.errors.length) (out.got ? notice() : job).set({ kind: 'bad', title: 'Not everything came over', text: out.errors.join('\n') })
  }
  for (const f of wanted.filter(f => f.loose)) install(f.paths, games.find(g => g.id === f.game), true)
  autoSync(true)
}

function menu() {
  const g = current()
  const item = (text, run) => el('button', { onclick() { $('#menu').hidePopover(); run() } }, text)
  const mods = listed(g).filter(m => !m.twin), what = view.cat === 'all' ? 'mods' : CATS[view.cat].toLowerCase()
  const all = on => {
    const n = mods.filter(m => m.enabled !== on).length
    return n > 1 && item(`Switch ${on ? 'on' : 'off'} ${n} ${what}${view.find ? ' found' : ''}`, () => toggleAll(on))
  }
  $('#menu').replaceChildren(...[
    ...setsOf(g.id).slice(0, 6).map(s => item(`Use “${s.name}”`, () => useSet(s))),
    g.mods.length > 0 && item('Mod sets', setsSheet),
    item('Import mods', () => importSheet()),
    g.folder && g.mods.length > 0 && item('Find doubles', doublesSheet),
    all(false), all(true),
    g.folder && item('Open mods folder', () => open('folder')),
    item('Change mods folder', () => pickFolder(false)),
    g.picked && item('Find mods folder for me', () => pickFolder(true)),
    g.installed ? item('Open game folder', () => open('game folder')) : item('Choose game folder', () => pickFolder(false, true)),
    item(`Browse ${new URL(g.site).host}`, () => open('site')),
    item('Sync with another device', devicesSheet),
    me.can_add_to_steam && item('Add Baffle to Steam', () => invoke('add_to_steam').catch(oops)),
  ].filter(Boolean))
  const at = $('#more').getBoundingClientRect()
  Object.assign($('#menu').style, { top: `${at.bottom + 8}px`, right: `${innerWidth - at.right}px` })
}

// ---------------------------------------------------------------- syncing

let me = { clients: [] } // this device and the ones it knows
const here = () => me.deck ? 'Steam Deck' : 'PC'
const plural = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`

async function loadDevices() {
  me = await invoke('devices')
  document.documentElement.classList.toggle('gamemode', me.game_mode)
  devicesOpen?.redraw()
}

let devicesOpen = null, connecting = false, trouble = '', waiting = 0
async function devicesSheet() {
  await loadDevices().catch(oops)
  const opened = question(done => {
    devicesOpen = { close: () => done(null), redraw: () => $('#ask').replaceChildren(...parts()) }
    const act = (what, args) => invoke(what, args).catch(oops).then(loadDevices)
    const toggle = (text, checked, change) => el('label.state', {}, text, el('span.switch', {}, el('input', { type: 'checkbox', role: 'switch', checked, onchange() { change(this.checked) } })))
    const shut = el('button.quiet', { onclick: () => done(null) }, 'Close')
    const plugins = () => [
      toggle('Sync plugins too', me.plugins, on => act('set_plugins', { on }).then(() => on && autoSync(true))),
      el('p', {}, 'Plugins and other mods in the game\'s folder run with the game. Turn this on on both devices, and only for one you trust. The device that connects asks before it copies or deletes any.'),
    ]
    const parts = () => me.host ? [
      el('h2', {}, `Syncs with ${me.host.name}`),
      el('p', {}, syncing ? 'Syncing now.' : trouble || (localStorage.synced ? `Last synced ${new Date(+localStorage.synced).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })}.` : 'Not synced yet.')),
      me.plugins && waiting > 0 && el('p', {}, el('b', {}, `${plural(waiting, 'plugin')} waiting for your yes. Press Sync now.`)),
      toggle('Sync by itself', !me.by_hand, on => act('set_by_hand', { on: !on }).then(() => autoSync())),
      el('p', {}, `It does while Baffle is open on both. A mod you delete here is deleted there too, and the other way round. Switching mods on and off stays separate.`),
      ...plugins(),
      el('footer', {},
        el('button.quiet', { onclick: () => act('forget', { key: me.host.key }).then(look) }, 'Disconnect'), shut,
        el('button.main', { autofocus: true, disabled: syncing, onclick: () => { done(null); sync() } }, 'Sync now')),
    ] : [
      el('h2', {}, 'Sync with another device'),
      el('p', {}, 'One device is the host. The other one connects to it, and both end up with the same mods.'),
      toggle(`Make this ${here()} the host`, me.hosting, on => act('set_hosting', { on }).then(look)),
      ...me.hosting ? [
        el('p', {}, 'Now open this window on the other device and choose ', el('b', {}, me.name), '.', ...me.address ? [' If it isn\'t in the list, enter the address ', el('b', {}, me.address), '.'] : []),
        me.clients.length && el('div.rows', {}, me.clients.map(c => el('div.row', {}, el('span', {}, el('b', {}, c.name), el('small', {}, 'Can sync with this host')),
          el('button', { onclick: () => act('forget', { key: c.key }) }, 'Forget')))),
        ...plugins(),
      ] : [el('h3', {}, 'Or connect to a host'), rows, address],
      el('footer', {}, shut),
    ].filter(Boolean)

    // Hosts in the network, looked for as long as the list is there.
    const rows = el('div.rows'), input = el('input', { type: 'text', placeholder: 'Address, like 192.168.1.20', ariaLabel: 'Address of the host', spellcheck: false })
    const connectTo = addr => { if (addr && !connecting) connect(addr) }
    const address = el('form.field', { onsubmit(e) { e.preventDefault(); connectTo(input.value.trim()) } }, input, el('button', { type: 'submit' }, 'Connect'))
    let now
    const list = found => {
      if (now === (now = JSON.stringify(found))) return // or the focus is lost
      rows.replaceChildren(...found.map(f => el('div.row', {}, el('span', {}, el('b', {}, f.name), el('small', {}, f.addr.split(':')[0])), el('button', { onclick: () => connectTo(f.addr) }, 'Connect'))))
      if (!found.length) rows.replaceChildren(el('p.row', {}, 'Looking for a host in your network'))
    }
    let looking = false
    async function look() {
      if (looking) return
      looking = true
      while (devicesOpen && !me.host && !me.hosting) list(await invoke('find_hosts').catch(() => []))
      looking = false
    }
    list([])
    look()
    return parts()
  })
  await opened
  devicesOpen = null
}

async function connect(addr) {
  connecting = true
  try {
    await invoke('pair', { addr })
    delete localStorage.synced
    trouble = ''
    await loadDevices()
    devicesOpen?.close()
    sync()
  } catch (e) { oops(e) }
  connecting = false
}

/** Both devices show the same code, or there's someone else in between. */
let pairing = null
function askPair({ who, code }) {
  const mine = pairing = { over: false }
  devicesOpen?.close()
  question(done => {
    mine.close = () => done(null)
    if (mine.over) queueMicrotask(mine.close)
    return [
      el('h2', {}, `Connect with ${who}?`),
      el('p', {}, `${who} should show this code too. Say yes on both.`),
      el('div.code', {}, code),
      el('footer', {}, el('button.quiet', { onclick: () => done(false) }, 'No, cancel'), el('button.main', { autofocus: true, onclick: () => done(true) }, 'Yes, it\'s the same')),
    ]
  }).then(yes => {
    if (mine.over) return
    invoke('pair_answer', { yes: !!yes })
    if (yes) (mine.wait = notice()).set({ kind: 'busy', icon: 'sync', title: `Waiting for ${who}`, text: 'Say yes there too' })
  })
}
function endPair() {
  if (!pairing) return
  pairing.over = true
  pairing.close?.()
  pairing.wait?.close()
  pairing = null
}

/** "3 mods to this PC, 1 to FINN-PC, 1 deleted" */
function tally(games, host) {
  const n = key => games.reduce((sum, g) => sum + g[key].length, 0)
  const got = n('got'), sent = n('sent'), gone = n('removed_here') + n('removed_there')
  const sets = games.some(g => g.sets) && 'mod sets updated'
  return [got && `${plural(got, 'mod')} to this ${here()}`, sent && `${got ? sent : plural(sent, 'mod')} to ${host}`, gone && `${gone} deleted`, sets].filter(Boolean).join(', ')
}

let syncing = false, synced = 0
/** Quietly means by itself: it only shows up when there is something to copy. */
async function sync(quiet = false) {
  if (syncing || run || importing || !me.host) return
  syncing = true
  trouble = ''
  const host = me.host.name, stop = () => invoke('stop_sync')
  const gameName = id => games.find(g => g.id === id)?.name
  let job = null, over = false
  const tell = p => {
    if (over || (quiet && p.checking)) return
    job ??= notice()
    const done = p.total ? p.done / p.total : null
    job.set({ kind: 'busy', icon: 'sync', title: p.checking ? `Comparing with ${host}` : `Syncing with ${host}`, text: p.name || gameName(p.game), share: done != null && `${Math.floor(done * 100)}%`, done, stop })
  }
  const go = (sure, approved = []) => {
    const progress = new window.__TAURI__.core.Channel()
    progress.onmessage = tell
    return invoke('sync', { sure, approved, progress })
  }
  try {
    if (!quiet) tell({ checking: true, name: 'Looking for it in your network' })
    let out = await go(false)
    if (out.ask) {
      job?.close()
      job = null
      if (quiet) { trouble = 'These mods folders haven\'t been synced before. Press Sync now to see what would change.'; return }
      if (!await askSync(out.games, host)) return
      out = await go(true)
    }
    // Plugins are only copied after a yes, and by itself it doesn't ask.
    let left = out.games.flatMap(g => g.plugins)
    if (left.length && !quiet) {
      job?.close()
      job = null
      const approved = await askPlugins(out.games, host)
      if (approved?.length) {
        out = together(out, await go(true, approved))
        left = out.games.flatMap(g => g.plugins)
      }
    } else if (left.length) tellWaiting(left)
    else delete localStorage.waiting
    waiting = left.length
    over = true
    synced = localStorage.synced = Date.now()
    const text = tally(out.games, host), errors = out.games.flatMap(g => g.errors), notes = out.games.flatMap(g => g.notes)
    const skipped = quiet ? [] : [
      ...out.skipped.map(id => `${gameName(id)} has a mods folder on only one of the two. Start it once on the other.`),
      ...new Set(out.games.map(g => g.plugins_off).filter(Boolean)),
      ...left.length ? [`${plural(left.length, 'plugin')} not synced`] : [],
    ]
    if (text) await load()
    if (text || !quiet) (job ??= notice()).set({ kind: 'good', icon: 'sync', title: text || left.length ? `Synced with ${host}` : `Already the same as ${host}`, text: [text, ...skipped, ...notes].filter(Boolean).join('\n') })
    else job?.close()
    if (out.launch) askLaunch(out.launch)
    if (errors.length) notice().set({ kind: 'bad', title: `${plural(errors.length, 'mod')} didn't sync`, text: errors.join('\n') })
  } catch (e) {
    over = true
    if (e === 'Stopped') job?.close()
    else {
      trouble = String(e)
      if (job) job.set({ kind: 'bad', title: `Couldn't sync with ${host}`, text: trouble })
    }
    load() // some may have arrived
  } finally {
    syncing = false
    devicesOpen?.redraw()
  }
}

function askSync(reports, host) {
  return question(done => [
    el('h2', {}, `Sync with ${host}?`),
    el('div.rows', {}, reports.map(r => el('div.row', {}, el('span', {}, el('b', {}, games.find(g => g.id === r.game).name), el('small', {}, [tally([r], host) || 'Already the same', r.bytes && size(r.bytes)].filter(Boolean).join(' · ')))))),
    el('p', {}, `Where both have a different version of a mod, the one on ${host} is kept and the other goes to the trash.`),
    el('footer', {}, el('button.quiet', { onclick: () => done(null) }, 'Not now'), el('button.main', { autofocus: true, onclick: () => done(true) }, 'Sync')),
  ])
}

/** What two passes of one sync did, together. */
function together(first, then) {
  const games = then.games.map(g => {
    const was = first.games.find(f => f.game === g.game)
    const all = ['got', 'sent', 'removed_here', 'removed_there'].map(k => [k, [...was?.[k] ?? [], ...g[k]]])
    // What went wrong the first time usually goes wrong again.
    const once = ['notes', 'errors'].map(k => [k, [...new Set([...was?.[k] ?? [], ...g[k]])]])
    return { ...g, ...Object.fromEntries([...all, ...once]), sets: g.sets || was?.sets }
  })
  return { ...then, games, launch: then.launch ?? first.launch }
}

/** Says once that plugins are waiting, not every time it looks. */
function tellWaiting(plugins) {
  const ids = plugins.map(p => p.id).sort().join()
  if (localStorage.waiting === ids) return
  localStorage.waiting = ids
  notice().set({ kind: 'good', slow: true, icon: 'plugins', title: `${plural(plugins.length, 'plugin')} to sync`, text: 'Press ⇄, then Sync now, to see them.' })
}

function askPlugins(reports, host) {
  const does = { get: `Copy to this ${here()}`, send: `Copy to ${host}`, drophere: `Delete here, as on ${host}`, dropthere: `Delete on ${host}, as here` }
  const picked = new Set(reports.flatMap(r => r.plugins.map(p => p.id)))
  const rows = reports.flatMap(r => r.plugins.map(p => el('label.row', {},
    el('input', { type: 'checkbox', checked: true, onchange() { this.checked ? picked.add(p.id) : picked.delete(p.id) } }),
    el('span', {}, el('b', { title: p.name }, p.name), el('small', {}, [games.find(g => g.id === r.game).name, does[p.step], size(p.size)].join(' · '))))))
  return question(done => [
    el('h2', {}, 'Sync plugins?'),
    el('div.rows', {}, rows),
    el('p', {}, 'Plugins are programs that run with the game. Tick only what you know the source of.'),
    el('footer', {}, el('button.quiet', { autofocus: true, onclick: () => done(null) }, 'Not now'), el('button.main', { onclick: () => done([...picked]) }, 'Sync ticked')),
  ])
}

/** Keeps up with the host while this window is in front. `now` when something just changed here. */
function autoSync(now) {
  if (me.host && !me.by_hand && document.hasFocus() && (now || Date.now() - synced > 20e3)) sync(true)
}

// ---------------------------------------------------------------- controller and arrow keys

const layer = () => $('#menu:popover-open') ?? [...document.querySelectorAll('dialog[open]')].at(-1) ?? document.body

/** Moves the focus to the nearest thing in that direction. */
function go(dx, dy) {
  const from = document.activeElement, all = [...layer().querySelectorAll('button, input')].filter(n => !n.disabled && n.checkVisibility() && !n.closest('[inert]'))
  if (!all.includes(from)) return reach(all.find(n => n.matches('.mod .open') && n.getBoundingClientRect().top > 100) ?? all.find(n => n.id === 'play' || n.matches('.main')) ?? all[0])
  const a = from.getBoundingClientRect(), card = from.closest('.mod')
  const nearest = nodes => {
    let best = null, least = Infinity
    for (const n of nodes) {
      if (n === from || (dy && card && n.closest('.mod') === card)) continue
      const b = n.getBoundingClientRect()
      const x = b.x + b.width / 2 - a.x - a.width / 2, y = b.y + b.height / 2 - a.y - a.height / 2
      const ahead = dx ? x * dx : y * dy
      if (ahead < 8 || (dy && (dy > 0 ? b.top < a.bottom - 4 : b.bottom > a.top + 4))) continue // up and down mean another row
      const gap = dx ? Math.max(0, b.top - a.bottom, a.top - b.bottom) : Math.max(0, b.left - a.right, a.left - b.right)
      const far = ahead + 3 * gap + .3 * Math.abs(dx ? y : x)
      if (far < least) [best, least] = [n, far]
    }
    return best
  }
  // The filters stick to the top of the window, in front of the cards further up.
  reach((card && nearest(all.filter(n => n.closest('#list')))) || nearest(all))
}
function reach(node) {
  if (!node) return
  node.focus({ preventScroll: true })
  node.scrollIntoView({ block: 'nearest', behavior: calm.matches ? 'auto' : 'smooth' })
  if (node.type === 'radio') node.click()
}

function back() {
  const top = layer()
  if (top.id === 'menu') top.hidePopover()
  else if (top !== document.body) top.close()
  else if (view.find) { $('#find input').value = view.find = ''; render() }
}
const next = (row, by) => {
  const all = [...row.querySelectorAll('button')], at = all.findIndex(b => b.ariaPressed === 'true')
  all[at + by]?.click()
}
const outside = run => () => { if (layer() === document.body) run() }
const typeIn = field => { field.focus(); if (me.game_mode) open('keyboard') }

// By the standard layout, which is what Steam's own virtual controller has.
const PAD = {
  0: () => { const n = document.activeElement; n.matches('input[type=search], input[type=text]') ? typeIn(n) : n === document.body ? go(0, 1) : n.click() },
  1: back,
  2: () => (layer() === document.body ? document.activeElement.closest('.mod') : layer())?.querySelector('.switch input:enabled')?.click(),
  3: outside(() => typeIn($('#find input'))),
  4: outside(() => next($('#games'), -1)), 5: outside(() => next($('#games'), 1)),
  6: outside(() => next($('#tabs'), -1)), 7: outside(() => next($('#tabs'), 1)),
  8: outside(() => $('#add').click()), 9: () => layer() === document.body ? $('#more').click() : back(),
  12: () => go(0, -1), 13: () => go(0, 1), 14: () => go(-1, 0), 15: () => go(1, 0),
}
const held = {} // button -> when it does its thing again
function poll() {
  const pads = [...navigator.getGamepads()].filter(Boolean)
  if (!pads.length) return polling = false
  requestAnimationFrame(poll)
  const now = performance.now(), tilt = (axis, way) => pads.some(p => p.axes[axis] * way > .6)
  const stick = { 12: () => tilt(1, -1), 13: () => tilt(1, 1), 14: () => tilt(0, -1), 15: () => tilt(0, 1) }
  for (const [id, act] of Object.entries(PAD)) {
    if (!pads.some(p => p.buttons[id]?.pressed) && !stick[id]?.()) { delete held[id]; continue }
    const first = !(id in held)
    if (!first && now < held[id]) continue
    held[id] = first ? now + 380 : now + 110
    // The controller is also heard while a game is in front.
    if (!document.hasFocus() || (!first && !stick[id])) continue
    document.documentElement.classList.add('pad')
    act()
  }
  const scroll = pads.map(p => p.axes[3] ?? 0).find(v => Math.abs(v) > .2)
  if (scroll && document.hasFocus()) (layer() === document.body ? $('#scroller') : $('.rows', layer()))?.scrollBy(0, scroll * 20)
}
let polling = false
const listen = () => { if (!polling) { polling = true; poll() } }

// ---------------------------------------------------------------- updates

/** Says so when an update has just been installed. */
async function sayUpdated() {
  const version = await window.__TAURI__.app.getVersion()
  if (localStorage.version && localStorage.version !== version) notice().set({ kind: 'good', title: `Baffle is now ${version}` })
  localStorage.version = version
}

async function offerUpdate() {
  const version = await invoke('find_update')
  if (!version) return
  const button = $('#update')
  button.textContent = `Update to ${version}`
  button.hidden = false
  button.animate({ opacity: [0, 1], translate: ['0 -14px', '0 0'], scale: [.9, 1] }, { duration: 600, easing: SPRING })
  button.onclick = async () => {
    button.disabled = true
    const job = notice()
    const tell = p => job.set(p < 100
      ? { kind: 'busy', icon: 'steam', title: `Downloading Baffle ${version}`, text: 'Baffle restarts when it has finished', share: `${p}%`, done: p / 100 }
      : { kind: 'busy', icon: 'steam', title: `Installing Baffle ${version}`, text: 'Restarting in a moment', done: 1 })
    const progress = new window.__TAURI__.core.Channel()
    progress.onmessage = tell
    tell(0)
    try {
      await invoke('install_update', { progress }) // restarts the app when it works
    } catch (e) {
      job.set({ kind: 'bad', title: `Baffle ${version} didn't install`, text: String(e) })
      button.disabled = false
    }
  }
}

// ---------------------------------------------------------------- wiring

for (const d of document.querySelectorAll('dialog')) d.onclick = e => { if (e.target === d) d.close() } // the backdrop
for (const b of document.querySelectorAll('[data-win]')) b.onclick = () => appWindow[b.dataset.win]()
$('#menu').addEventListener('beforetoggle', e => { if (e.newState === 'open') menu() })
$('#add').onclick = addSheet
$('#sort').onclick = () => {
  const keys = Object.keys(SORTS)
  view.sort = localStorage.sort = keys[(keys.indexOf(view.sort) + 1) % keys.length]
  render()
}
$('#find input').oninput = e => { view.find = e.target.value.trim(); render() }
addEventListener('keydown', e => {
  const typing = e.target.matches?.('input[type=search]'), modal = $('dialog[open]')
  const way = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key]
  const text = typing || e.target.matches?.('input[type=text]')
  if (way && !e.ctrlKey && !e.altKey && !e.shiftKey && !(text && way[0]) && e.target.type !== 'radio') { e.preventDefault(); go(...way) }
  if (e.key === 'Enter' && e.target.type === 'checkbox') e.target.click()
  if (modal) return
  if ((e.key === '/' && !typing) || (e.key === 'f' && e.ctrlKey)) { e.preventDefault(); $('#find input').focus() }
  if (e.ctrlKey && games[e.key - 1]) show(games[e.key - 1].id)
  if (e.key === 'Escape' && typing) { e.target.value = view.find = ''; e.target.blur(); render() }
})
addEventListener('contextmenu', e => { if (!e.target.matches('input')) e.preventDefault() })
addEventListener('resize', () => { if (current()) { mark($('#games'), view.game); mark($('#tabs'), view.cat) } })
addEventListener('focus', () => { load(); autoSync(); lookForNew() }) // mods may have changed, or the game may have run, while we were away
addEventListener('pointermove', () => document.documentElement.classList.remove('pad'))
addEventListener('gamepadconnected', listen)
$('#devices').onclick = devicesSheet
setInterval(autoSync, 60e3)

const on = (event, run) => window.__TAURI__.event.listen(event, e => run(e.payload))
on('pair', askPair)
on('paired', endPair)
on('devices', () => {
  loadDevices()
  notice().set({ kind: 'good', icon: 'sync', title: 'Connected', text: `It can now sync with this ${here()}` })
})
on('served', async s => {
  await load()
  const n = [s.got.length && `${plural(s.got.length, 'mod')} came in`, s.sent.length && `${plural(s.sent.length, 'mod')} went out`, s.removed.length && `${s.removed.length} deleted`, s.sets && 'mod sets updated']
  notice().set({ kind: 'good', icon: 'sync', title: `${s.who} synced`, text: [n.filter(Boolean).join(', '), ...s.notes].join('\n') })
  if (s.launch) askLaunch(s.launch)
})

window.__TAURI__.webview.getCurrentWebview().onDragDropEvent(({ payload }) => {
  const over = payload.type === 'enter' || payload.type === 'over'
  $('#drop').classList.toggle('on', over)
  if (payload.type === 'drop') install(payload.paths)
})

$('#notices').showPopover()
await loadDevices().catch(console.warn)
await moveSets().catch(oops)
await load().catch(e => oops(e))
$('#games').append(...games.map(g => el('button', { 'data-id': g.id, onclick: () => show(g.id) }, g.name)))
$('#art').append(...games.map((g, i) => el('img', { alt: '', 'data-game': g.id, style: `--from: ${i ? 5 : -5}%`, onerror() { this.remove() }, src: convertFileSrc(`hero/${g.id}`, 'art') })))
$('#drop b').textContent = 'Drop to install'
await document.fonts.ready
render({ entrance: true })
if (!localStorage.version) importSheet(true)
sayUpdated()
autoSync()
lookForNew()
offerUpdate().catch(console.warn) // offline is fine
