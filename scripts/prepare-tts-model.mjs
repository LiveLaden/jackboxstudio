import { createHash } from 'node:crypto'
import { createWriteStream } from 'node:fs'
import { access, copyFile, mkdir, mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { spawnSync } from 'node:child_process'
import { Readable } from 'node:stream'
import { pipeline } from 'node:stream/promises'

const root = resolve(import.meta.dirname, '..')
const assetDirectory = join(root, 'src-tauri', 'resources', 'kitten-nano-en-v0_1-fp16')
const modelArchiveUrl =
  'https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kitten-nano-en-v0_1-fp16.tar.bz2'
const lexiconUrl =
  'https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/lexicon-en-us.txt'
const modelArchiveSha256 =
  'f35dac93754fe2ac97c66e1f468311d0d2130f7f0f5a89bfa1197e09a0cbdec5'
const lexiconSha256 =
  '8b67ae549a465eee78f92ecb74644ad90c3c58ce65f19c68baf85878a10ef73a'
const resourceSha256 = {
  'model.fp16.onnx': '6b42d25df767db408d95738b464f02168a9cfb76367c1b2b9e90095485981407',
  'voices.bin': '138cf3a7afd0ebf1f9d6fb72f49e960ef8405252eaff5d130cf3fba1b038a741',
  'tokens.txt': '934a4188addc7665dd3410256bb622169242357fbb99d840d9351209b486dabb',
  LICENSE: 'cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30',
  'lexicon-en-us.txt': lexiconSha256,
}

async function download(url, destination) {
  const response = await fetch(url, { redirect: 'follow' })
  if (!response.ok || !response.body) {
    throw new Error(`Download failed (${response.status}): ${url}`)
  }
  await pipeline(Readable.fromWeb(response.body), createWriteStream(destination))
}

async function sha256(path) {
  const { readFile } = await import('node:fs/promises')
  return createHash('sha256').update(await readFile(path)).digest('hex')
}

async function hasRequiredAssets() {
  const required = [
    'model.fp16.onnx',
    'voices.bin',
    'tokens.txt',
    'lexicon-en-us.txt',
    'LICENSE',
    'THIRD_PARTY_NOTICES.md',
    'BSD-3-Clause-vorbis_rs.txt',
  ]
  try {
    await Promise.all(required.map((name) => access(join(assetDirectory, name))))
    await copyFile(
      join(root, 'THIRD_PARTY_NOTICES.md'),
      join(assetDirectory, 'THIRD_PARTY_NOTICES.md'),
    )
    await copyFile(
      join(root, 'LICENSES', 'BSD-3-Clause-vorbis_rs.txt'),
      join(assetDirectory, 'BSD-3-Clause-vorbis_rs.txt'),
    )
    const results = await Promise.all(
      Object.entries(resourceSha256).map(async ([name, expected]) => [
        name,
        await sha256(join(assetDirectory, name)),
        expected,
      ]),
    )
    return results.every(([, actual, expected]) => actual === expected)
  } catch {
    return false
  }
}

async function main() {
  if (await hasRequiredAssets()) {
    console.log('Offline English TTS assets are already prepared.')
    return
  }

  const work = await mkdtemp(join(tmpdir(), 'tmp2-tts-'))
  const archive = join(work, 'kitten-model.tar.bz2')
  const lexicon = join(work, 'lexicon-en-us.txt')
  const extracted = join(work, 'extracted')
  await mkdir(extracted)

  try {
    console.log('Downloading the pinned Kitten English TTS model and lexicon…')
    await Promise.all([download(modelArchiveUrl, archive), download(lexiconUrl, lexicon)])
    if ((await sha256(archive)) !== modelArchiveSha256) {
      throw new Error('Kitten model archive checksum mismatch.')
    }
    if ((await sha256(lexicon)) !== lexiconSha256) {
      throw new Error('English lexicon checksum mismatch.')
    }

    const modelFolder = 'kitten-nano-en-v0_1-fp16'
    const files = [
      `${modelFolder}/model.fp16.onnx`,
      `${modelFolder}/voices.bin`,
      `${modelFolder}/tokens.txt`,
      `${modelFolder}/LICENSE`,
    ]
    const extraction = spawnSync(
      'tar',
      ['-xjf', archive, '-C', extracted, '--strip-components=1', ...files],
      { encoding: 'utf8' },
    )
    if (extraction.status !== 0) {
      throw new Error(
        `Could not extract TTS model assets with tar: ${extraction.stderr || extraction.error}`,
      )
    }

    await mkdir(assetDirectory, { recursive: true })
    for (const name of ['model.fp16.onnx', 'voices.bin', 'tokens.txt', 'LICENSE']) {
      await copyFile(join(extracted, name), join(assetDirectory, name))
    }
    await copyFile(lexicon, join(assetDirectory, 'lexicon-en-us.txt'))
    await copyFile(
      join(root, 'THIRD_PARTY_NOTICES.md'),
      join(assetDirectory, 'THIRD_PARTY_NOTICES.md'),
    )
    await copyFile(
      join(root, 'LICENSES', 'BSD-3-Clause-vorbis_rs.txt'),
      join(assetDirectory, 'BSD-3-Clause-vorbis_rs.txt'),
    )
    console.log('Pinned offline English TTS assets prepared.')
  } finally {
    await rm(work, { recursive: true, force: true })
  }
}

main().catch((error) => {
  console.error(error instanceof Error ? error.message : String(error))
  process.exitCode = 1
})
