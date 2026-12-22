| DEEPER - the points of the liquid metal.
| Copyright (c) 2026 haruka_apps. MIT License.

	.text

| void wobble(const s16 (*points)[6], u16 pairs, s16 (*out)[4],
|             const struct wobble *how)
| Every second point lies opposite to the one before it.

	.globl	wobble
wobble:
	movem.l	%d2-%d7/%a2-%a6,-(%sp)
	movea.l	48(%sp),%a0
	movea.l	56(%sp),%a1
	movea.l	60(%sp),%a6		| matrix (9), radius, distance, x, y
	lea	wave_table,%a2
	lea	view_reciprocal,%a3
	movea.w	18(%a6),%a4		| radius
	movea.w	20(%a6),%a5		| distance
wb_next:
	| Turn the first one of the pair.
	movem.w	(%a0)+,%d1-%d3
	.irp	row,0,6,12
	move.w	\row(%a6),%d0
	muls.w	%d1,%d0
	move.w	\row+2(%a6),%d4
	muls.w	%d2,%d4
	add.l	%d4,%d0
	move.w	\row+4(%a6),%d4
	muls.w	%d3,%d4
	add.l	%d4,%d0
	add.l	%d0,%d0
	add.l	%d0,%d0
	.if	\row < 12
	move.l	%d0,-(%sp)		| the upper word counts
	.endif
	.endr
	swap	%d0
	move.w	%d0,%d3
	move.w	(%sp)+,%d2
	addq.l	#2,%sp
	move.w	(%sp)+,%d1
	addq.l	#2,%sp
	bsr.s	wb_point
	addq.l	#6,%a0			| the opposite one
	neg.w	%d1
	neg.w	%d2
	neg.w	%d3
	bsr.s	wb_point
	subq.w	#1,54(%sp)
	bne.s	wb_next
	movem.l	(%sp)+,%d2-%d7/%a2-%a6
	rts

| d1-d3: direction. Writes x, y, shade, z.
wb_point:
	move.w	%d1,%d4
	asr.w	#8,%d4			| slope to the right, 1.0 = 64
	move.w	%d2,%d5
	asr.w	#8,%d5			| slope downwards
	move.w	%a4,%d6			| radius
	.irp	wave,0,256,512
	move.w	(%a0)+,%d0
	.if	\wave
	addi.w	#\wave,%d0
	.endif
	add.w	0(%a2,%d0.w),%d6
	add.w	2(%a2,%d0.w),%d4
	add.w	4(%a2,%d0.w),%d5
	.endr
	| Shade from the slopes.
	andi.w	#255,%d4
	andi.w	#255,%d5
	add.w	%d4,%d4
	add.w	%d5,%d5
	lea	metal_side,%a2
	move.w	(%a2,%d4.w),%d7
	lea	metal_up,%a2
	add.w	(%a2,%d5.w),%d7
	lea	wave_table,%a2
	| Place in space, then on the screen.
	move.w	%d3,%d0
	muls.w	%d6,%d0
	add.l	%d0,%d0
	add.l	%d0,%d0
	swap	%d0
	add.w	%a5,%d0
	move.w	%d0,6(%a1)
	andi.w	#0x7FFE,%d0
	move.w	(%a3,%d0.w),%d0
	move.w	%d1,%d4
	muls.w	%d6,%d4
	add.l	%d4,%d4
	add.l	%d4,%d4
	swap	%d4
	muls.w	%d0,%d4
	add.l	%d4,%d4
	swap	%d4
	add.w	22(%a6),%d4
	move.w	%d4,(%a1)+
	move.w	%d2,%d5
	muls.w	%d6,%d5
	add.l	%d5,%d5
	add.l	%d5,%d5
	swap	%d5
	muls.w	%d0,%d5
	add.l	%d5,%d5
	swap	%d5
	add.w	24(%a6),%d5
	move.w	%d5,(%a1)+
	move.w	%d7,(%a1)+
	addq.l	#2,%a1
	rts

	.bss
	.even
	.globl	wave_table
wave_table: .ds.w 3*32*4		| per wave and place: radius, slopes
