| DEEPER - turning, projecting and collecting polygons.
| Copyright (c) 2026 haruka_apps. MIT License.
|
| A point is the sum of three turned coordinates. Many points share their x,
| y or z, so every turned coordinate is kept for the rest of the picture,
| and so is every finished point.

	.text

| struct point: numbers (offsets) of its x, y, z in the table of coordinates,
| stamp, then what comes out: x and y on the screen, outcode, distance
	.equ	P_STAMP,6
	.equ	P_X,8
	.equ	P_Y,10
	.equ	P_CODE,12
	.equ	P_Z,14
| struct coordinate: right, down, ahead (in 1/4 units), stamp, value (* 8)
	.equ	C_STAMP,6
	.equ	C_VALUE,8

| Adds (or, for the first one, loads) the turned coordinate at a4+\o.
	.macro	COORD o, column, first
	move.w	\o(%a4),%d0
	lea	(%a3,%d0.w),%a6
	cmp.w	C_STAMP(%a6),%d5
	beq.s	7f
	bsr.w	turn_\column
7:	.if	\first
	movem.w	(%a6),%d1-%d3
	.else
	add.w	(%a6)+,%d1
	add.w	(%a6)+,%d2
	add.w	(%a6),%d3
	.endif
	.endm

| Turns the coordinate at a6 (one column of the matrix).
	.macro	TURN column, shift
turn_\column:
	move.w	%d5,C_STAMP(%a6)
	.irp	row,0,2,4
	move.w	C_VALUE(%a6),%d0
	muls.w	view_matrix+\shift+\row,%d0
	add.l	%d0,%d0
	swap	%d0
	.if	\shift == 12
	add.w	view_offset+\row,%d0
	.endif
	move.w	%d0,\row(%a6)
	.endr
	rts
	.endm

	TURN	x, 0
	TURN	y, 6
	TURN	z, 12

| s16 *collect(const struct view *v, const u8 *polygons, const u16 *list,
|              s16 *out)
| list: number of polygons, then the offset of each one.
| polygon: number of points - 1, darkest colour, colour, flags (1: darker
| with the distance, 4: twice as fast, 2: only if it faces the camera),
| offsets of the points, clockwise.
| out: colour, number of points - 1, x, y of all points and the first one
| again; a colour of 0 ends the list. Returns its place.
| Outcodes: 1 left, 2 right, 4 above, 8 below, 16 too near.
	.globl	collect
collect:
	movem.l	%d2-%d7/%a2-%a6,-(%sp)
	movea.l	48(%sp),%a0
	movea.l	(%a0)+,%a2		| points
	movea.l	(%a0),%a3		| coordinates
	movea.l	60(%sp),%a1
	lea	view_reciprocal,%a5
	move.w	view_stamp,%d5
	movea.l	56(%sp),%a0
	move.w	(%a0)+,%d0
	move.l	%a0,56(%sp)
	bra.w	co_count
co_next:
	move.w	%d0,co_left
	movea.l	56(%sp),%a0
	move.w	(%a0)+,%d0
	move.l	%a0,56(%sp)
	movea.l	52(%sp),%a0
	adda.w	%d0,%a0
	move.l	%a0,co_polygon
	move.l	%a1,co_start
	move.w	(%a0),%d7
	addq.l	#8,%a0
	addq.l	#2,%a1
	move.w	%d7,(%a1)+
	moveq	#-1,%d4			| outcodes and-ed
	moveq	#0,%d6			| or-ed
co_point:
	move.w	(%a0)+,%d0
	lea	(%a2,%d0.w),%a4
	cmp.w	P_STAMP(%a4),%d5
	bne.s	co_new
co_have:
	move.l	P_X(%a4),(%a1)+
	move.w	P_CODE(%a4),%d0
	or.w	%d0,%d6
	and.w	%d0,%d4
	dbra	%d7,co_point
	tst.w	%d4
	bne.w	co_drop			| all of it beyond one edge
	movea.l	co_start,%a4
	move.l	4(%a4),(%a1)+		| the first point again
	movea.l	co_polygon,%a0
	tst.w	%d6
	bne.w	co_clip
co_inside:
	move.w	6(%a0),%d1		| flags
	btst	#1,%d1
	bne.w	co_facing
co_front:
	move.w	4(%a0),%d2
	lsr.w	#1,%d1
	bcc.s	co_colour
	move.w	8(%a0),%d0		| 1/256 of the distance of a point
	move.b	P_Z(%a2,%d0.w),%d0
	bmi.s	co_colour		| behind us
	ext.w	%d0
	asr.w	#1,%d0
	btst	#1,%d1			| flag 4 before the shift
	bne.s	1f
	asr.w	#1,%d0
1:	sub.w	%d0,%d2
	cmp.w	2(%a0),%d2
	bge.s	co_colour
	move.w	2(%a0),%d2
co_colour:
	move.w	%d2,(%a4)
	move.w	co_left,%d0
co_count:
	dbra	%d0,co_next
	clr.w	(%a1)
	move.l	%a1,%d0
	movea.l	%a1,%a0			| gcc expects pointers there
	movem.l	(%sp)+,%d2-%d7/%a2-%a6
	rts

co_new:
	move.w	%d5,P_STAMP(%a4)
	COORD	0, x, 1
	COORD	2, y, 0
	COORD	4, z, 0
	move.w	%d3,P_Z(%a4)
	moveq	#0,%d0			| outcode
	cmpi.w	#256,%d3
	blt.s	co_near
	andi.w	#0xFFFE,%d3
	move.w	(%a5,%d3.w),%d3		| 200 * 32768 / z
	muls.w	%d3,%d1
	add.l	%d1,%d1
	swap	%d1
	addi.w	#128,%d1
	bpl.s	1f
	addq.w	#1,%d0
	bra.s	2f
1:	cmpi.w	#256,%d1
	ble.s	2f
	addq.w	#2,%d0
2:	muls.w	%d3,%d2
	add.l	%d2,%d2
	swap	%d2
	addi.w	#128,%d2
	bpl.s	1f
	addq.w	#4,%d0
	bra.s	2f
1:	cmpi.w	#256,%d2
	ble.s	2f
	addq.w	#8,%d0
2:	movem.w	%d0-%d2,-(%sp)		| code, x, y
	move.w	(%sp)+,P_CODE(%a4)
	move.l	(%sp)+,P_X(%a4)
	bra.w	co_have
co_near:
	moveq	#16,%d0
	move.w	%d0,P_CODE(%a4)
	bra.w	co_have

co_drop:
	movea.l	co_start,%a1
	move.w	co_left,%d0
	bra.w	co_count

	| Is it seen from the front? (first three points)
co_facing:
	movem.w	4(%a4),%d0/%d2-%d4/%d6-%d7
	sub.w	%d0,%d3			| x1 - x0
	sub.w	%d2,%d4			| y1 - y0
	sub.w	%d0,%d6			| x2 - x0
	sub.w	%d2,%d7			| y2 - y0
	muls.w	%d3,%d7
	muls.w	%d4,%d6
	cmp.l	%d6,%d7
	bgt.w	co_front
	bra.s	co_drop

	| Partly outside: let clip() cut it, in C.
co_clip:
	btst	#4,%d6
	bne.s	1f			| no use looking at points behind us
	btst	#1,7(%a0)
	beq.s	1f
	movem.w	4(%a4),%d0/%d2-%d4/%d6-%d7
	sub.w	%d0,%d3
	sub.w	%d2,%d4
	sub.w	%d0,%d6
	sub.w	%d2,%d7
	muls.w	%d3,%d7
	muls.w	%d4,%d6
	cmp.l	%d6,%d7
	ble.s	co_drop
1:	pea	2(%a4)
	move.l	%a0,-(%sp)
	move.l	56(%sp),-(%sp)		| the view
	jsr	clip
	lea	12(%sp),%sp
	movea.l	co_start,%a4
	move.w	view_stamp,%d5
	tst.l	%d0
	beq.s	co_drop
	| d0: number of points
	lsl.w	#2,%d0
	lea	8(%a4,%d0.w),%a1
	movea.l	co_polygon,%a0
	move.w	6(%a0),%d1
	bra.w	co_front

| Interrupt at the start of every vertical blank.
	.globl	vsync_entry
vsync_entry:
	movem.l	%d0-%d2/%a0-%a1,-(%sp)
	jsr	vsync
	movem.l	(%sp)+,%d0-%d2/%a0-%a1
	rte

	.bss
	.even
	.globl	view_matrix, view_offset, view_stamp, view_reciprocal
view_matrix:	.ds.w	9		| 3 columns: right, down, ahead (* 16384)
view_offset:	.ds.w	3		| in 1/4 units
view_stamp:	.ds.w	1
co_left:	.ds.w	1
co_polygon:	.ds.l	1
co_start:	.ds.l	1
view_reciprocal: .ds.w	16384		| by z in 1/4 units, even ones only
