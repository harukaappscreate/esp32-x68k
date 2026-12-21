| PENGUIN STRIKE boot sector (1024 bytes, loaded by the IPL-ROM at $2000).
| Copyright (c) 2026 haruka_apps. MIT License.
|
| Reads the game from the floppy with IOCS _B_READ, 8 KB (one track side)
| at a time, starting at cylinder 0 head 1, to $10000 and jumps there.

	.text
	.globl	boot
boot:
	bra.s	entry
nchunks:
	.word	0			| patched by tools/mkdisk.py
	.ascii	"PENGUIN STRIKE / haruka_apps"
	.even
entry:
	move.w	nchunks(%pc),%d5
	beq.s	fail
	moveq	#0,%d6			| chunk number (0 = this track side)
	lea	0x10000,%a4
next:
	addq.w	#1,%d6
	moveq	#0,%d2
	move.w	%d6,%d2
	lsr.w	#1,%d2			| cylinder
	swap	%d2			| cylinder << 16
	move.w	%d6,%d0
	andi.w	#1,%d0			| head
	lsl.w	#8,%d0
	or.w	%d0,%d2
	ori.l	#0x03000001,%d2		| N=3 (1024 bytes), R=1
	move.w	#0x9070,%d1		| PDA $90 (drive 0), mode $70
	move.l	#8192,%d3
	movea.l	%a4,%a1
	moveq	#0x46,%d0		| _B_READ
	trap	#15
	andi.l	#0xF8FFFF00,%d0
	bne.s	fail
	adda.l	#8192,%a4
	subq.w	#1,%d5
	bne.s	next
	jmp	0x10000
fail:
	move.w	#0x07FE,0xE82200	| magenta background: load failed
1:	bra.s	1b
