// Packs dist into a signed .crx (CRX3): node scripts/pack-crx.mjs <key.pem> <out.crx>
// The key decides the extension's ID. A missing key file is made; keep it outside the repository.
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign } from "node:crypto";
import { existsSync } from "node:fs";
import { readdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { crc32, deflateRawSync } from "node:zlib";

const root = path.resolve(import.meta.dirname, "..");
const [keyFile, outFile] = process.argv.slice(2);
if (!keyFile || !outFile) throw new Error("Use: node scripts/pack-crx.mjs <key.pem> <out.crx>");
if (!path.relative(path.resolve(root, "..", ".."), path.resolve(keyFile)).startsWith("..")) {
  throw new Error("Keep the key outside the repository.");
}

/** A plain zip with fixed dates, so the same files give the same bytes. */
async function zip(folder) {
  const names = (await readdir(folder, { recursive: true, withFileTypes: true }))
    .filter((entry) => entry.isFile())
    .map((entry) => path.relative(folder, path.join(entry.parentPath, entry.name)).split(path.sep).join("/"))
    .sort();
  const files = [], directory = [];
  let offset = 0;
  for (const name of names) {
    const data = await readFile(path.join(folder, name));
    const packed = deflateRawSync(data, { level: 9 });
    const label = Buffer.from(name);
    const common = Buffer.alloc(26);
    common.writeUInt16LE(20, 0); // version needed
    common.writeUInt16LE(0x0800, 2); // names are UTF-8
    common.writeUInt16LE(8, 4); // deflate
    common.writeUInt16LE(0x0021, 8); // 1980-01-01
    common.writeUInt32LE(crc32(data), 10);
    common.writeUInt32LE(packed.length, 14);
    common.writeUInt32LE(data.length, 18);
    common.writeUInt16LE(label.length, 22);
    const local = Buffer.concat([Buffer.from("PK\x03\x04", "latin1"), common, label, packed]);
    const tail = Buffer.alloc(14);
    tail.writeUInt32LE(offset, 10);
    directory.push(Buffer.concat([Buffer.from("PK\x01\x02\x14\x00", "latin1"), common, tail, label]));
    files.push(local);
    offset += local.length;
  }
  const central = Buffer.concat(directory);
  const end = Buffer.alloc(22);
  end.write("PK\x05\x06", 0, "latin1");
  end.writeUInt16LE(names.length, 8);
  end.writeUInt16LE(names.length, 10);
  end.writeUInt32LE(central.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...files, central, end]);
}

// The header is a protobuf message with byte fields only.
function varint(value) {
  const bytes = [];
  for (; value > 127; value >>>= 7) bytes.push((value & 127) | 128);
  return Buffer.from([...bytes, value]);
}
const field = (number, data) => Buffer.concat([varint((number << 3) | 2), varint(data.length), data]);
const uint32 = (value) => { const data = Buffer.alloc(4); data.writeUInt32LE(value); return data; };

if (!existsSync(keyFile)) {
  const { privateKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
  await writeFile(keyFile, privateKey.export({ type: "pkcs8", format: "pem" }), { mode: 0o600 });
}
const key = createPrivateKey(await readFile(keyFile));
const publicKey = createPublicKey(key).export({ type: "spki", format: "der" });
const id = createHash("sha256").update(publicKey).digest().subarray(0, 16);

const archive = await zip(path.join(root, "dist"));
const signedData = field(1, id);
const signature = sign("sha256", Buffer.concat([Buffer.from("CRX3 SignedData\0"), uint32(signedData.length), signedData, archive]), key);
const header = Buffer.concat([field(2, Buffer.concat([field(1, publicKey), field(2, signature)])), field(10000, signedData)]);
await writeFile(outFile, Buffer.concat([Buffer.from("Cr24"), uint32(3), uint32(header.length), header, archive]));

const letters = [...id.toString("hex")].map((digit) => String.fromCharCode(97 + Number.parseInt(digit, 16))).join("");
console.log(`Packed ${outFile} (ID ${letters})`);
