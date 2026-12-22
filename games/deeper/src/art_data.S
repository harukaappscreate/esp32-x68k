| DEEPER - pictures for the text screen (made by tools/mkart.py).
| Copyright (c) 2026 haruka_apps. MIT License.
	.section .rodata
	.even
	.globl	art_sky, art_rings
art_sky:	.incbin	"build/sky.bin"
art_rings:	.incbin	"build/rings.bin"

	.section .later,"a"
	.even
	.globl	back_tunnel, back_fractal
back_tunnel:	.incbin	"build/tunnel.bin"
back_fractal:	.incbin	"build/fractal.bin"
