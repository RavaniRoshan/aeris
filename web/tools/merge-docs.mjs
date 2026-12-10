import { cpSync, existsSync, rmSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const docsDist = join(root, 'docs-site', 'dist')
const target = join(root, 'dist', 'docs')
if (!existsSync(join(docsDist, 'index.html'))) {
  throw new Error(`Starlight output missing: ${docsDist}/index.html`)
}
rmSync(target, { recursive: true, force: true })
cpSync(docsDist, target, { recursive: true })
console.log(`merged Starlight docs into ${target}`)
