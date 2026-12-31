const { File } = require('megajs')
const { createWriteStream } = require('node:fs')
const { mkdir, stat } = require('node:fs/promises')
const { pipeline } = require('node:stream/promises')
const { join } = require('node:path')

async function main() {
  const response = await fetch('https://api.github.com/repos/storytold/lightcraft/issues/7557')
  if (!response.ok) throw new Error('GitHub issue HTTP ' + response.status)
  const issue = await response.json()
  const link = issue.body.match(/https:\/\/mega\.nz\/folder\/[\w-]+#[\w-]+/)[0]
  const folder = await File.fromURL(link).loadAttributes()
  const files = new Map()
  function collect(node) {
    if (node.directory) for (const child of node.children || []) collect(child)
    else files.set(node.name.toUpperCase(), node)
  }
  collect(folder)
  await mkdir('samples', { recursive: true })
  for (const number of [3899, 3900, 3932, 3933]) {
    const name = 'IMG_' + number + '.CR2'
    const source = files.get(name)
    if (!source) throw new Error('Missing sample ' + name)
    const dest = join('samples', name)
    await pipeline(source.download(), createWriteStream(dest))
    const { size } = await stat(dest)
    if (!size || size !== source.size) throw new Error('Incomplete sample ' + name)
    console.log(name, size)
  }
}
main().catch(error => { console.error(error); process.exit(1) })
