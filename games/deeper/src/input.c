/* DEEPER - joystick 1 and the keyboard.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"

/* Keys come from the matrix (_BITSNS, what is held down) and from the buffer
 * (_B_KEYINP, so that a short tap is never missed). */
static u8 tap[8];

static void press(u8 bit) { tap[bit] = 6; }

static void taps(void) {
    u16 guard = 0;
    while (iocs0(IOCS_B_KEYSNS) && guard++ < 16) {
        u16 k = (u16)iocs0(IOCS_B_KEYINP) >> 8;
        switch (k & 0x7F) {
        case 0x3C: press(0); break;                       /* arrows */
        case 0x3E: press(1); break;
        case 0x3B: press(2); break;
        case 0x3D: press(3); break;
        case 0x2A: case 0x2B: press(4); break;            /* Z, X */
        case 0x35: case 0x1D: press(4); press(5); break;  /* space, return */
        case 0x21: tap[6] = 1; break;                     /* F */
        }
    }
}

u16 input(void) {
    u16 b = 0, i;
    u8 g3 = (u8)key_group(3), g5 = (u8)key_group(5), g6 = (u8)key_group(6), g7 = (u8)key_group(7);
    u8 joy = (u8)~PPI_A;
    taps();
    if ((g7 & 0x10) || (joy & 1)) b |= IN_UP;
    if ((g7 & 0x40) || (joy & 2)) b |= IN_DOWN;
    if ((g7 & 0x08) || (joy & 4)) b |= IN_LEFT;
    if ((g7 & 0x20) || (joy & 8)) b |= IN_RIGHT;
    if ((g6 & 0x20) || (g5 & 0x0C) || (joy & 0x60)) b |= IN_FIRE;
    if ((g6 & 0x20) || (g3 & 0x20) || (joy & 0x60)) b |= IN_START;
    for (i = 0; i < 7; i++)
        if (tap[i]) {
            tap[i]--;
            b |= 1 << i;
        }
    return b;
}
