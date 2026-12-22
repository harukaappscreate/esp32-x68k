| DEEPER - polygon filling on the graphic screen (256 colours, one word per
| dot, 1024 bytes per line).
| Copyright (c) 2026 haruka_apps. MIT License.
|
| Points are given clockwise as seen on the screen (y grows downwards), so
| edges that go down are on the right and edges that go up on the left. Both
| neighbours of an edge step it from its upper end in the same way: no gaps
| and no dots drawn twice.

	.text

	.equ	LINES,256

| x = \x (word), y0 = \y, down to y0 + \dy (words, dy > 0), \dx = its width.
| Writes x for every line to the table at a1 (which holds one word per line).
| Destroys all of them and a1. The loop is written out; how far to jump into
| it is worked out so that X is 0 (nothing to carry into the first line).
	.macro	EDGE x, dx, y, dy
	add.w	\y,\y
	adda.w	\y,%a1
	add.w	\dy,\dy
	muls.w	(%a6,\dy\().w),\dx	| dx * (32768 / dy)
	add.l	\dx,\dx			| 16.16
	swap	\dx			| fraction in the upper half
	swap	\x
	move.w	#0x8000,\x
	swap	\x
	add.w	\dy,\dy			| 4 bytes per line
	move.w	#LINES*4,\y
	sub.w	\dy,\y
	jmp	9f(%pc,\y\().w)
9:	.rept	LINES
	move.w	\x,(%a1)+
	addx.l	\dx,\x
	.endr
	.endm

| void polygons_draw(const s16 *list)
| list: what collect() made. All points inside of the screen (0..256).
	.globl	polygons_draw
polygons_draw:
	movem.l	%d2-%d7/%a2-%a6,-(%sp)
	movea.l	48(%sp),%a0
pf_polygon:
	move.w	(%a0)+,%d0		| colour
	beq.w	pf_end
	move.w	%d0,%d1
	swap	%d0
	move.w	%d1,%d0
	move.l	%d0,-(%sp)
	lea	inverse,%a6
	lea	right_x,%a3
	move.w	(%a0)+,%d7
	move.w	(%a0)+,%d0		| x0
	move.w	(%a0)+,%d1		| y0
	move.w	%d1,%a4			| upper end
	move.w	%d1,%a5			| lower end
pf_next:
	move.w	(%a0)+,%d2		| x1
	move.w	(%a0)+,%d3		| y1
	move.w	%d3,%d5
	sub.w	%d1,%d5			| dy
	beq.w	pf_flat
	blt.w	pf_left
	| Down: right side, from (d0, d1).
	cmpa.w	%d3,%a5
	bge.s	1f
	movea.w	%d3,%a5
1:	move.w	%d2,%d4
	sub.w	%d0,%d4			| dx
	movea.l	%a3,%a1
	movea.w	%d2,%a2			| keep x1
	EDGE	%d0,%d4,%d1,%d5
	move.w	%a2,%d0
	move.w	%d3,%d1
	dbra	%d7,pf_next
	bra.w	pf_fill
pf_left:
	| Up: left side, from (d2, d3) down to (d0, d1).
	cmpa.w	%d3,%a4
	ble.s	1f
	movea.w	%d3,%a4
1:	neg.w	%d5
	move.w	%d0,%d4
	sub.w	%d2,%d4			| dx
	lea	left_x,%a1
	movea.w	%d2,%a2
	move.w	%d3,%d6
	EDGE	%d2,%d4,%d6,%d5
	move.w	%a2,%d0
	move.w	%d3,%d1
	dbra	%d7,pf_next
	bra.s	pf_fill
pf_flat:
	move.w	%d2,%d0
	dbra	%d7,pf_next

pf_fill:
	move.w	%a4,%d0
	move.w	%a5,%d6
	sub.w	%d0,%d6			| lines
	ble.w	pf_none
	subq.w	#1,%d6
	add.w	%d0,%d0
	lea	left_x,%a2
	adda.w	%d0,%a2
	adda.w	%d0,%a3
	moveq	#9,%d1
	ext.l	%d0
	lsl.l	%d1,%d0
	movea.l	draw_page,%a1
	adda.l	%d0,%a1
	| Eight registers full of colour.
	move.l	(%sp),%d7
	move.l	%a0,(%sp)
	move.l	%d7,%d2
	move.l	%d7,%d3
	move.l	%d7,%d4
	move.l	%d7,%d5
	movea.l	%d7,%a4
	movea.l	%d7,%a5
	movea.l	%d7,%a6
	bra.w	pf_line
	.rept	24
	move.l	%d7,-(%a0)
	.endr
pf_end3:
	lea	1024(%a1),%a1
	dbra	%d6,pf_line
	bra.s	pf_done
pf_odd:
	addq.w	#1,%d0
	move.w	%d7,-(%a0)
	cmpi.w	#-24,%d0
	blt.w	pf_wide
	add.w	%d0,%d0
	jmp	pf_end3(%pc,%d0.w)
pf_line:
	move.w	(%a2)+,%d0
	move.w	(%a3)+,%d1
	sub.w	%d1,%d0			| minus the number of dots
	bge.s	pf_skip
	add.w	%d1,%d1
	lea	(%a1,%d1.w),%a0
	asr.w	#1,%d0
	bcs.s	pf_odd
	cmpi.w	#-24,%d0
	blt.w	pf_wide
	add.w	%d0,%d0
	jmp	pf_end3(%pc,%d0.w)
pf_skip:
	lea	1024(%a1),%a1
	dbra	%d6,pf_line
pf_done:
	movea.l	(%sp)+,%a0
	bra.w	pf_polygon
pf_none:
	addq.l	#4,%sp
	bra.w	pf_polygon
pf_end:
	movem.l	(%sp)+,%d2-%d7/%a2-%a6
	rts

pf_wide:
	| 48 dots and more: up to 8 long words one by one, then 8 at a time.
	moveq	#7,%d1
	and.w	%d0,%d1
	add.w	%d1,%d1
	asr.w	#3,%d0
	addq.w	#1,%d0
	add.w	%d0,%d0
	add.w	%d0,%d0
	jmp	pf_ones(%pc,%d1.w)
pf_ones:
	.rept	8
	move.l	%d7,-(%a0)
	.endr
	jmp	pf_wend(%pc,%d0.w)
	.rept	16
	movem.l	%d2-%d5/%d7/%a4-%a6,-(%a0)
	.endr
pf_wend:
	lea	1024(%a1),%a1
	dbra	%d6,pf_line
	bra.w	pf_done

| void mesh_draw(const s16 *faces, const s16 (*points)[4])
| faces: numbers (times 8) of 3 points each, clockwise; -1 ends the list.
| points: x, y, shade, -. All of them inside of the screen. The shade runs
| evenly over each triangle; triangles seen from behind are left out.
	.globl	mesh_draw
mesh_draw:
	movem.l	%d2-%d7/%a2-%a6,-(%sp)
	move.l	48(%sp),mesh_face
mesh_next:
	movea.l	mesh_face,%a0
	movea.l	52(%sp),%a1
mesh_try:
	move.w	(%a0)+,%d0
	bmi.w	ts_exit
	lea	(%a1,%d0.w),%a2
	move.w	(%a0)+,%d0
	lea	(%a1,%d0.w),%a3
	move.w	(%a0)+,%d0
	lea	(%a1,%d0.w),%a4
	movem.w	(%a2),%d0-%d1
	movem.w	(%a3),%d2-%d3
	movem.w	(%a4),%d4-%d5
	sub.w	%d0,%d2			| x1 - x0
	sub.w	%d1,%d3			| y1 - y0
	sub.w	%d0,%d4			| x2 - x0
	sub.w	%d1,%d5			| y2 - y0
	move.w	%d2,%d6
	muls.w	%d5,%d6
	muls.w	%d3,%d4
	sub.l	%d4,%d6			| twice the size of the triangle
	ble.s	mesh_try
	move.l	%a0,mesh_face
	| Change of the shade per dot to the right.
	move.w	4(%a2),%d7
	move.w	4(%a3),%d0
	sub.w	%d7,%d0
	muls.w	%d5,%d0
	move.w	4(%a4),%d2
	sub.w	%d7,%d2
	muls.w	%d3,%d2
	sub.l	%d2,%d0
	lsl.l	#8,%d0
	divs.w	%d6,%d0
	bvc.s	1f
	moveq	#0,%d0
1:	ext.l	%d0
	lsl.l	#8,%d0
	swap	%d0
	move.l	%d0,mesh_step
	lea	mesh_points,%a0
	move.l	(%a2)+,(%a0)+
	move.w	(%a2),(%a0)+
	move.l	(%a3)+,(%a0)+
	move.w	(%a3),(%a0)+
	move.l	(%a4)+,(%a0)+
	move.w	(%a4),(%a0)+
	move.l	-(%a2),(%a0)+
	move.w	4(%a2),(%a0)+
	lea	mesh_points,%a0

	lea	inverse,%a6
	moveq	#2,%d7
	move.w	(%a0)+,%d0		| x0
	move.w	(%a0)+,%d1		| y0
	move.w	(%a0)+,%d6		| s0
	move.w	%d1,%a4			| upper end
	move.w	%d1,%a5			| lower end
ts_next:
	move.w	(%a0)+,%d2		| x1
	move.w	(%a0)+,%d3		| y1
	move.w	%d3,%d5
	sub.w	%d1,%d5			| dy
	beq.w	ts_flat
	blt.w	ts_left
	cmpa.w	%d3,%a5
	bge.s	1f
	movea.w	%d3,%a5
1:	move.w	%d2,%d4
	sub.w	%d0,%d4
	lea	right_x,%a1
	movea.w	%d2,%a2
	EDGE	%d0,%d4,%d1,%d5
	move.w	%a2,%d0
	move.w	%d3,%d1
	move.w	(%a0)+,%d6
	dbra	%d7,ts_next
	bra.w	ts_fill
ts_left:
	cmpa.w	%d3,%a4
	ble.s	1f
	movea.w	%d3,%a4
1:	neg.w	%d5
	move.w	%d0,%d4
	sub.w	%d2,%d4
	lea	left_x,%a1
	movea.w	%d2,%a2			| x1
	movea.w	%d5,%a3			| dy
	move.w	%d3,%d1
	EDGE	%d2,%d4,%d1,%d5
	| The shade along the same edge, from s1 to s0.
	move.w	(%a0)+,%d2		| s1
	move.w	%d6,%d4
	sub.w	%d2,%d4
	move.w	%d2,%d6
	lea	left_s,%a1
	move.w	%d3,%d1
	add.w	%d1,%d1
	add.w	%d1,%d1
	adda.w	%d1,%a1
	move.w	%a3,%d5
	add.w	%d5,%d5
	muls.w	(%a6,%d5.w),%d4
	add.l	%d4,%d4
	swap	%d4
	swap	%d2
	move.w	#0x8000,%d2
	swap	%d2
	add.w	%d5,%d5
	move.w	#LINES*4,%d1
	sub.w	%d5,%d1
	jmp	9f(%pc,%d1.w)
9:	.rept	LINES
	move.l	%d2,(%a1)+
	addx.l	%d4,%d2
	.endr
	move.w	%a2,%d0
	move.w	%d3,%d1
	dbra	%d7,ts_next
	bra.s	ts_fill
ts_flat:
	move.w	%d2,%d0
	move.w	(%a0)+,%d6
	dbra	%d7,ts_next

ts_fill:
	move.w	%a4,%d0
	move.w	%a5,%d6
	sub.w	%d0,%d6
	ble.w	ts_done
	subq.w	#1,%d6
	add.w	%d0,%d0
	lea	left_x,%a2
	lea	right_x,%a3
	lea	left_s,%a4
	adda.w	%d0,%a2
	adda.w	%d0,%a3
	adda.w	%d0,%a4
	adda.w	%d0,%a4
	moveq	#9,%d1
	ext.l	%d0
	lsl.l	%d1,%d0
	movea.l	draw_page,%a1
	adda.l	%d0,%a1
	move.l	mesh_step,%d7
	move.w	#1024,%d5
	bra.w	ts_line
	.rept	LINES
	move.w	%d0,(%a0)+
	addx.l	%d7,%d0
	.endr
ts_end4:
	adda.w	%d5,%a1
	dbra	%d6,ts_line
	bra.w	ts_done
ts_line:
	move.w	(%a2)+,%d2
	move.w	(%a3)+,%d3
	move.l	(%a4)+,%d0
	move.w	%d2,%d1
	add.w	%d2,%d2
	lea	(%a1,%d2.w),%a0
	sub.w	%d3,%d1			| minus the number of dots
	bge.s	ts_skip
	add.w	%d1,%d1
	add.w	%d1,%d1			| leaves X = 1: the shade is 1 higher
	jmp	ts_end4(%pc,%d1.w)
ts_skip:
	adda.w	%d5,%a1
	dbra	%d6,ts_line
ts_done:
	bra.w	mesh_next
ts_exit:
	movem.l	(%sp)+,%d2-%d7/%a2-%a6
	rts

	.bss
	.even
left_x:	.ds.w	LINES+2
right_x:.ds.w	LINES+2
left_s:	.ds.l	LINES+2
mesh_face: .ds.l 1
mesh_step: .ds.l 1
mesh_points: .ds.w 12
	.globl	draw_page
draw_page: .ds.l 1
| 32768 / n (inverse[1] is one less, to fit).
	.globl	inverse
inverse: .ds.w	LINES+2
