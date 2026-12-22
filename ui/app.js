const { invoke, convertFileSrc } = window.__TAURI__.core
const appWindow = window.__TAURI__.window.getCurrentWindow()
const $ = (sel, from = document) => from.querySelector(sel)
const calm = matchMedia('(prefers-reduced-motion: reduce)')
const SPRING = getComputedStyle(document.documentElement).getPropertyValue('--spring')

const CATS = { tracks: 'Tracks', bikes: 'Bikes', paints: 'Paints', rider: 'Rider gear', tyres: 'Tyres', misc: 'Other' }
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
      el('div.text', {}, el('h3', { title: m.label }, m.label), el('p', {}, facts(m))), el('label.switch', {}, box))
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
  const words = view.find.toLowerCase().split(/\s+/).filter(Boolean)
  const hit = m => words.every(w => `${m.label} ${m.rel} ${m.author ?? ''} ${m.location ?? ''}`.toLowerCase().includes(w))
  const shown = g.mods.filter(m => hit(m) && (view.cat === 'all' || m.category === view.cat)).sort(SORTS[view.sort][1])

  const before = new Map([...document.querySelectorAll('.mod')].map(n => [n, n.getBoundingClientRect()]))
  const sections = Object.entries(CATS).map(([cat, title]) => {
    const mods = shown.filter(m => m.category === cat)
    return mods.length && el('section', {},
      view.cat === 'all' && el('h2', {}, title, el('small', {}, String(mods.length))),
      el('div.grid' + (cat === 'tracks' ? '.tracks' : ''), {}, mods.map(card)))
  }).filter(Boolean)
  $('#list').replaceChildren(...(sections.length ? sections : [empty(g)]))
  move(before, entrance)
  chrome(g)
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
  return say('No mods yet', 'Drop a zip, rar, 7z, pkz or pnt file anywhere in this window.', el('button.main', { onclick: addSheet }, 'Add mods'))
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
  ].filter(Boolean).join(', ') + (g.installed ? '' : `. ${g.name} itself isn't installed on this PC.`)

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
}

async function pickFolder(reset) {
  try {
    if (await invoke('pick_folder', { game: view.game, reset })) await load({ entrance: true })
  } catch (e) { oops(e) }
}

const WAITING = 'Waiting for your answer'
let run = null // the install that's going. Files added meanwhile join it.
function install(paths) {
  const game = current()
  if (!game.folder) return notice().set({ kind: 'bad', title: `${game.name} has no mods folder yet`, text: 'Start the game once so it can make one.' })
  const files = paths.map(path => ({ game, path }))
  if (run) { run.files.push(...files); run.tell() } else if (files.length) installAll(files)
}

async function installAll(files) {
  const job = notice(), added = new Set(), names = [], errors = []
  let n = 0, title = 'Installing', replaced = 0, note
  const name = () => files[n].path.split(/[\\/]/).pop()
  const tell = (now = title) => job.set({ kind: 'busy', icon: 'misc', title: title = now, text: name(), share: files.length > 1 && `${n + 1}/${files.length}`, done: title === WAITING ? 0 : null })
  run = { files, tell }
  for (; n < files.length; n++) {
    try {
      const out = await installOne(files[n], tell)
      if (!out) continue // they chose not to
      names.push(name())
      replaced += out.replaced
      note ??= out.note
      show(files[n].game.id)
      await load()
      for (const m of current().mods.filter(m => m.enabled && out.installed.some(f => f === m.rel || f.startsWith(m.rel + '/')))) {
        added.add(m)
        const node = m.card?.node
        if (node) { node.classList.remove('new'); void node.offsetWidth; node.classList.add('new') }
      }
    } catch (e) { errors.push(e) }
  }
  run = null

  if (names.length) {
    const paints = [...added].filter(m => m.category === 'paints'), mods = [...added].filter(m => m.category !== 'paints')
    const main = mods.length ? mods : paints, only = main.length === 1 && main[0]
    const what = only ? only.label : main.length ? `${main.length} ${mods.length ? 'mods' : 'paints'}` : some(names)
    const extra = mods.length && paints.length && `${paints.length} paint${paints.length === 1 ? '' : 's'}`
    const text = note ?? [only ? facts(only) : some(main.map(m => m.label)), extra].filter(Boolean).join(' · ')
    job.set({ kind: 'good', title: `${replaced === names.length ? 'Replaced' : 'Installed'} ${what}`, text })
  }
  if (errors.length) (names.length ? notice() : job).set({ kind: 'bad', title: `${errors.length === 1 ? 'One file' : `${errors.length} files`} didn't install`, text: errors.join('\n') })
  else if (!names.length) job.close()
}

/** Resolves with what the backend did, or null if a question was cancelled. */
async function installOne({ game, path }, tell) {
  const answers = {}
  for (;;) {
    tell(answers.replace ? 'Replacing' : 'Installing')
    const out = await invoke('install', { game: game.id, path, answers })
    if (!out.ask && !out.conflicts.length) return { ...out, replaced: !!answers.replace }
    tell(WAITING)
    const answer = await (out.ask ? askWhere(out.ask) : askReplace(game.id, out.conflicts))
    if (!answer) return null
    answers[out.ask?.kind ?? 'replace'] = answer
  }
}

// ---------------------------------------------------------------- messages

const BADGES = { good: 'check', bad: 'alert' }

/**
 * A message at the bottom of the window. `set` changes it in place, so a job keeps the same one from
 * start to finish. Kinds: `busy` stays, `good` leaves by itself, `bad` waits until it's dismissed.
 * `share` is the short figure on the right, `done` how full the bar is (0 to 1) when that's known.
 */
function notice() {
  const box = $('#notices'), badge = el('span.badge'), title = el('b'), text = el('small'), share = el('span.share', { ariaHidden: 'true' })
  const node = el('div.notice', {}, badge, el('div', {}, title, text), share, el('button.icon', { ariaLabel: 'Dismiss', onclick: close }, icon('x')), el('i.bar'))
  let now = {}, timer
  const wait = () => { clearTimeout(timer); if (now.kind === 'good') timer = setTimeout(close, 4500) }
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
      for (const n of old) $('button', n).click()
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
    Added: new Date(m.added * 1000).toLocaleDateString(undefined, { dateStyle: 'medium' }), File: m.rel,
  }
  const fill = () => {
    sheet.replaceChildren(
      el('div.art', {}, picture(m)),
      el('h2', {}, m.label),
      el('label.state', {}, m.category === 'bikes' || m.category === 'tracks' ? 'Load in game' : 'Use in game', el('span.switch', {}, box)),
      el('dl', {}, Object.entries(rows).filter(([, v]) => v).flatMap(([k, v]) => [el('dt', {}, k), el('dd', {}, v)])),
      el('footer', {},
        el('button', { onclick: () => open(m.rel, m.enabled) }, icon('folder'), 'Show file'),
        el('button', { onclick: () => remove(m) }, icon('trash'), 'Move to trash')))
    sheet.showModal()
  }
  // The card's plate or photo grows into the sheet.
  const art = $('.plate, .pic', c.node)
  if (!document.startViewTransition || calm.matches) return fill()
  art.style.viewTransitionName = 'art'
  document.startViewTransition(() => { art.style.viewTransitionName = ''; fill() })
}

async function remove(m) {
  try {
    await invoke('remove', { game: view.game, rel: m.rel, enabled: m.enabled })
    $('#sheet').close()
    notice().set({ kind: 'good', icon: 'trash', title: `${m.label} is in the trash` })
    await load()
  } catch (e) { oops(e) }
}

/** Shows the question sheet. Resolves with whatever `done` is called with, or null when closed. */
async function question(build) {
  const sheet = $('#ask')
  while (sheet.open) await new Promise(r => sheet.addEventListener('close', r, { once: true })) // one at a time
  return new Promise(resolve => {
    let answer = null
    sheet.onclose = () => resolve(answer)
    sheet.replaceChildren(...build(v => { answer = v; sheet.close() }))
    sheet.showModal()
    $('[autofocus]', sheet)?.focus() // WebKit picks the first button
  })
}

const some = files => files.slice(0, 3).join(', ') + (files.length > 3 ? ` and ${files.length - 3} more` : '')

function askWhere({ kind, files, options }) {
  const paint = kind === 'paint'
  return question(done => {
    const ok = el('button.main', { disabled: true, onclick: () => done($('input:checked', rows)?.value) }, 'Install here')
    const rows = el('div.rows', { onchange: () => ok.disabled = false }, options.map(o => {
      const parts = o.split('/')
      const title = paint ? pretty(parts.at(-2)) + (parts.at(-1) === 'gloves' ? ' gloves' : '') : parts.at(-1)[0].toUpperCase() + parts.at(-1).slice(1)
      return el('label.row', {}, el('input', { type: 'radio', name: 'to', value: o }), el('span', {}, el('b', {}, title), el('small', {}, o)))
    }))
    const find = el('input', { type: 'search', placeholder: 'Search', ariaLabel: 'Search places', oninput() {
      for (const r of rows.children) r.hidden = !r.textContent.toLowerCase().includes(this.value.toLowerCase())
    } })
    const none = !options.length && 'There are no bikes or gear to paint yet. Install the bike first.'
    return [
      el('h2', {}, paint ? 'Which one is this paint for?' : 'What is in this package?'),
      el('p', {}, none || `${some(files)} doesn't say. The page you got it from should.`),
      options.length > 8 && el('label.field', {}, icon('find'), find), rows,
      el('footer', {}, el('button.quiet', { onclick: () => done(null) }, 'Cancel'), !none && ok),
    ].filter(Boolean)
  })
}

function askReplace(id, conflicts) {
  const { mods } = games.find(g => g.id === id)
  const old = new Set(conflicts.map(c => mods.find(m => m.rel === c || c.startsWith(m.rel + '/') || m.rel.startsWith(c + '/')) ?? { label: c }))
  const one = old.size === 1
  return question(done => [
    el('h2', {}, one ? 'You already have this one' : `You already have ${old.size} of these`),
    el('div.rows', {}, [...old].map(m => el('div.row', {}, el('span', {}, el('b', { title: m.label }, m.label), el('small', {}, m.rel ? facts(m) : ''))))),
    el('p', {}, `Replacing moves the old ${one ? 'version' : 'versions'} to the trash.`),
    el('footer', {}, el('button.quiet', { onclick: () => done(null) }, `Keep the old ${one ? 'one' : 'ones'}`), el('button.main', { autofocus: true, onclick: () => done(true) }, 'Replace')),
  ])
}

async function addSheet() {
  const g = current()
  const rows = el('div.rows', {}, el('p.row', {}, 'Looking in your Downloads folder'))
  const picked = question(done => [
    el('h2', {}, `Add mods to ${g.name}`),
    el('p', {}, 'Drop files anywhere in the window, or pick from here.'),
    rows,
    el('footer', {},
      el('button.quiet', { onclick: () => open('site') }, `Browse ${new URL(g.site).host}`),
      el('button.main', { autofocus: true, onclick: async () => { const f = await invoke('pick_files'); if (f.length) done(f) } }, 'Choose files')),
  ])
  invoke('downloads').then(found => {
    rows.replaceChildren(...found.map(f => el('div.row', {},
      el('span', {}, el('b', { title: f.name }, f.name), el('small', {}, `${size(f.size)}, ${new Date(f.added * 1000).toLocaleDateString(undefined, { dateStyle: 'medium' })}`)),
      el('button', { onclick() { this.disabled = true; $('#ask').close(); install([f.path]) } }, 'Install'))))
    if (!found.length) rows.replaceChildren(el('p.row', {}, 'No mods in your Downloads folder.'))
  })
  const files = await picked
  if (files) install(files)
}

function menu() {
  const g = current()
  const item = (text, run) => el('button', { onclick() { $('#menu').hidePopover(); run() } }, text)
  $('#menu').replaceChildren(...[
    g.folder && item('Open mods folder', () => open('folder')),
    item('Change mods folder', () => pickFolder(false)),
    g.picked && item('Find mods folder for me', () => pickFolder(true)),
    item(`Browse ${new URL(g.site).host}`, () => open('site')),
  ].filter(Boolean))
  const at = $('#more').getBoundingClientRect()
  Object.assign($('#menu').style, { top: `${at.bottom + 8}px`, right: `${innerWidth - at.right}px` })
}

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
  if (modal) return
  if ((e.key === '/' && !typing) || (e.key === 'f' && e.ctrlKey)) { e.preventDefault(); $('#find input').focus() }
  if (e.ctrlKey && games[e.key - 1]) show(games[e.key - 1].id)
  if (e.key === 'Escape' && typing) { e.target.value = view.find = ''; e.target.blur(); render() }
})
addEventListener('contextmenu', e => { if (!e.target.matches('input')) e.preventDefault() })
addEventListener('resize', () => { if (current()) { mark($('#games'), view.game); mark($('#tabs'), view.cat) } })
addEventListener('focus', () => load()) // mods may have changed, or the game may have run, while we were away

window.__TAURI__.webview.getCurrentWebview().onDragDropEvent(({ payload }) => {
  const over = payload.type === 'enter' || payload.type === 'over'
  $('#drop').classList.toggle('on', over)
  if (payload.type === 'drop') install(payload.paths)
})

$('#notices').showPopover()
await load().catch(e => oops(e))
$('#games').append(...games.map(g => el('button', { 'data-id': g.id, onclick: () => show(g.id) }, g.name)))
$('#art').append(...games.map((g, i) => el('img', { alt: '', 'data-game': g.id, style: `--from: ${i ? 5 : -5}%`, onerror() { this.remove() }, src: convertFileSrc(`hero/${g.id}`, 'art') })))
$('#drop b').textContent = 'Drop to install'
await document.fonts.ready
render({ entrance: true })
sayUpdated()
offerUpdate().catch(console.warn) // offline is fine
