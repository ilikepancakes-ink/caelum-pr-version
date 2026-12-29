// The encryption of group calls (livekit/crypt.rs says how it works), in a
// worker, which is where browsers hand out encoded frames.
'use strict';

const SALT = new TextEncoder().encode('LKFrameEncryptionKey');
const TAG = 16;
const NONCE = 12;

// What this device encrypts with: { index, key }.
let own = null;
// Frames encrypted so far, which no two may count the same.
let sent = 0n;
// The others' keys, by identity, then by index.
const theirs = new Map();
// Who sends in which of the pipes, by the pipe's id: { identity, injected }.
const senders = new Map();
// Pipes that wait for a key to show pictures: the pipe's id and what asks
// the sender for a whole picture.
const waiting = new Map();
// Keys are derived one after the other, so that the last one stays.
let deriving = Promise.resolve();

async function derive(secret) {
  const from = await crypto.subtle.importKey('raw', secret, 'HKDF', false, ['deriveKey']);
  const how = { name: 'HKDF', hash: 'SHA-256', salt: SALT, info: new ArrayBuffer(128) };
  const what = { name: 'AES-GCM', length: 128 };
  return crypto.subtle.deriveKey(how, from, what, false, ['encrypt', 'decrypt']);
}

// The length of what stays in the clear, which says what kind of frame it is:
// for sound and VP8, which is all that this device sends.
function clear(kind, frame) {
  const length = kind === 'audio' ? 1 : (frame[0] & 1) === 0 ? 10 : 3;
  return Math.min(length, frame.length);
}

// The same for H.264, which always starts with these zeros: up to the first
// part with pixels. 0 if it is something else.
function clearH264(frame) {
  if (frame[0] || frame[1] || (frame[2] !== 1 && (frame[2] || frame[3] !== 1))) return 0;
  for (let at = 0; at + 3 < frame.length; at++) {
    if (frame[at] || frame[at + 1] || frame[at + 2] !== 1) continue;
    if ([1, 5].includes(frame[at + 3] & 0x1f)) return at + 5;
  }
  return 0;
}

// Without what keeps the encrypted bytes of H.264 from looking like the start
// of something: a 3 after each two zeros.
function unescaped(data) {
  const plain = new Uint8Array(data.length);
  let length = 0;
  let zeros = 0;
  for (const byte of data) {
    if (zeros >= 2 && byte === 3) {
      zeros = 0;
      continue;
    }
    zeros = byte ? 0 : zeros + 1;
    plain[length++] = byte;
  }
  return plain.subarray(0, length);
}

function joined(...parts) {
  const all = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) {
    all.set(part, at);
    at += part.length;
  }
  return all.buffer;
}

async function lock(kind, frame) {
  if (!own) return null;
  const { index, key } = own;
  const nonce = new Uint8Array(NONCE);
  crypto.getRandomValues(nonce.subarray(0, 4));
  new DataView(nonce.buffer).setBigUint64(4, sent++);
  const header = frame.subarray(0, clear(kind, frame));
  const how = { name: 'AES-GCM', iv: nonce, additionalData: header, tagLength: TAG * 8 };
  const sealed = await crypto.subtle.encrypt(how, key, frame.subarray(header.length));
  return joined(header, new Uint8Array(sealed), nonce, [NONCE, index]);
}

function endsWith(frame, end) {
  const from = frame.length - end.length;
  return end.length > 0 && from >= 0 && end.every((byte, i) => frame[from + i] === byte);
}

async function unlock(id, kind, frame, ask) {
  const sender = senders.get(id);
  // What the server put in by itself.
  if (!sender || endsWith(frame, sender.injected)) return null;
  const h264 = kind === 'video' ? clearH264(frame) : 0;
  if (h264) {
    frame = new Uint8Array(joined(frame.subarray(0, h264), unescaped(frame.subarray(h264))));
  }
  const end = frame.length - 2 - NONCE;
  if (end < TAG || frame[frame.length - 2] !== NONCE) return null;
  const key = theirs.get(sender.identity)?.get(frame[frame.length - 1]);
  if (!key) {
    if (kind === 'video') waiting.set(id, ask);
    return null;
  }
  const nonce = frame.subarray(end, end + NONCE);
  // Not every browser says what a picture is encoded with. Of VP9 nothing
  // stays in the clear, and only the right guess opens.
  const usual = h264 || clear(kind, frame);
  const guesses = kind === 'audio' || h264 ? [usual] : [usual, 0];
  if (sender.nothingClear) guesses.reverse();
  for (const length of guesses) {
    const header = frame.subarray(0, Math.min(length, end));
    const how = { name: 'AES-GCM', iv: nonce, additionalData: header, tagLength: TAG * 8 };
    try {
      const open = await crypto.subtle.decrypt(how, key, frame.subarray(header.length, end));
      sender.nothingClear = length === 0;
      return joined(header, new Uint8Array(open));
    } catch {
      // Another guess, or a key that is not theirs.
    }
  }
  return null;
}

function pipe({ readable, writable, options }, ask) {
  const { id, kind } = options;
  const change = async (frame, controller) => {
    const bytes = new Uint8Array(frame.data);
    // Pauses in the sound are empty, and stay so.
    if (bytes.length) {
      const changed = id ? await unlock(id, kind, bytes, ask) : await lock(kind, bytes);
      if (!changed) return;
      frame.data = changed;
    }
    controller.enqueue(frame);
  };
  readable.pipeThrough(new TransformStream({ transform: change })).pipeTo(writable).catch(() => {
    // The connection closed.
  });
}

onrtctransform = ({ transformer }) => {
  pipe(transformer, () => transformer.sendKeyFrameRequest?.()?.catch?.(() => {}));
};

onmessage = ({ data }) => {
  if (data.pipe) pipe(data.pipe, () => {});
  if (data.track) {
    const { id, identity, injected } = data.track;
    if (identity) senders.set(id, { identity, injected });
    else senders.delete(id);
  }
  if (data.key) deriving = deriving.then(() => learn(data.key)).catch(() => {});
};

async function learn({ identity, index, secret }) {
  const key = await derive(secret);
  if (!identity) {
    own = { index, key };
    return;
  }
  if (!theirs.has(identity)) theirs.set(identity, new Map());
  theirs.get(identity).set(index, key);
  for (const [id, ask] of [...waiting]) {
    if (senders.get(id)?.identity !== identity) continue;
    waiting.delete(id);
    ask();
  }
}
