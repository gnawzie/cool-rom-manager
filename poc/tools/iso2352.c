/* iso2352: rebuild raw 2352-byte sectors from a 2048 B/sector ISO and emit to
 * stdout. EDC/ECC core from Neill Corlett's unecm (GPLv2) verbatim; sector
 * header assembly per ECMA-130. PoC for crm's ".iso vs Redump cue/bin" tier.
 *
 * build: gcc -O2 -o iso2352 iso2352.c
 * usage: ./iso2352 <in.iso> [m1|z0|m2f1]
 *   m1    MODE1/2352, header 01 00 00 00, EDC over frame[0,0x810) (default)
 *   z0    same but ECC computed with bytes 12..15 zeroed
 *   m2f1  MODE2/2352 form1: header 01 01 00 00, EDC at 0x818 over [0x10,0x818)
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef unsigned char u8;
typedef unsigned int u32;

static u8 ecc_f_lut[256], ecc_b_lut[256];
static u32 edc_lut[256];

static void eccedc_init(void) {
  u32 i, j, edc;
  for (i = 0; i < 256; i++) {
    j = (i << 1) ^ (i & 0x80 ? 0x11D : 0);
    ecc_f_lut[i] = j;
    ecc_b_lut[i ^ j] = i;
    edc = i;
    for (j = 0; j < 8; j++) edc = (edc >> 1) ^ (edc & 1 ? 0xD8018001 : 0);
    edc_lut[i] = edc;
  }
}

static void edc_computeblock(const u8 *src, u32 size, u8 *dest) {
  u32 edc = 0;
  while (size--) edc = (edc >> 8) ^ edc_lut[(edc ^ (*src++)) & 0xFF];
  dest[0] = edc & 0xFF; dest[1] = (edc >> 8) & 0xFF;
  dest[2] = (edc >> 16) & 0xFF; dest[3] = (edc >> 24) & 0xFF;
}

static void ecc_computeblock(u8 *src, u32 major_count, u32 minor_count,
                             u32 major_mult, u32 minor_inc, u8 *dest) {
  u32 size = major_count * minor_count;
  for (u32 major = 0; major < major_count; major++) {
    u32 index = (major >> 1) * major_mult + (major & 1);
    u8 ecc_a = 0, ecc_b = 0;
    for (u32 minor = 0; minor < minor_count; minor++) {
      u8 temp = src[index];
      index += minor_inc;
      if (index >= size) index -= size;
      ecc_a ^= temp; ecc_b ^= temp;
      ecc_a = ecc_f_lut[ecc_a];
    }
    ecc_a = ecc_b_lut[ecc_f_lut[ecc_a] ^ ecc_b];
    dest[major] = ecc_a;
    dest[major + major_count] = ecc_a ^ ecc_b;
  }
}

static void ecc_generate(u8 *sector, int zeroaddress) {
  u8 address[4];
  if (zeroaddress)
    for (int i = 0; i < 4; i++) { address[i] = sector[12 + i]; sector[12 + i] = 0; }
  ecc_computeblock(sector + 0xC, 86, 24, 2, 86, sector + 0x81C);
  ecc_computeblock(sector + 0xC, 52, 43, 86, 88, sector + 0x8C8);
  if (zeroaddress)
    for (int i = 0; i < 4; i++) sector[12 + i] = address[i];
}

enum { V_M1, V_Z0, V_M2F1 };

int main(int argc, char **argv) {
  if (argc < 2) { fprintf(stderr, "usage: iso2352 <in.iso> [m1|z0|m2f1]\n"); return 2; }
  int var = V_M1;
  if (argc > 2) {
    if (!strcmp(argv[2], "z0")) var = V_Z0;
    else if (!strcmp(argv[2], "m2f1")) var = V_M2F1;
  }
  eccedc_init();
  FILE *in = fopen(argv[1], "rb");
  if (!in) { perror("open"); return 1; }
  u8 sec[2352];
  memset(sec, 0, sizeof sec);
  sec[0] = 0x00; memset(sec + 1, 0xFF, 10); sec[11] = 0x00;
  sec[12] = 0x01; sec[13] = (var == V_M2F1) ? 0x01 : 0x00;
  sec[14] = sec[15] = 0x00;
  size_t got;
  while ((got = fread(sec + 16, 1, 2048, in)) == 2048) {
    if (var == V_M2F1) {
      memset(sec + 0x810, 0, 8);
      edc_computeblock(sec + 0x10, 0x808, sec + 0x818);
      ecc_generate(sec, 1);
    } else {
      edc_computeblock(sec, 0x810, sec + 0x810);
      memset(sec + 0x814, 0, 8);
      ecc_generate(sec, var == V_Z0 ? 1 : 0);
    }
    fwrite(sec, 1, 2352, stdout);
  }
  fclose(in);
  return 0;
}
