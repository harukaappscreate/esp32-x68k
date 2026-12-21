| 32-bit multiply for the MC68000 (gcc calls __mulsi3).
| Copyright (c) 2026 haruka_apps. MIT License.

	.text
	.globl	__mulsi3
__mulsi3:
	move.l	%d2,-(%sp)
	move.w	10(%sp),%d0		| a.lo
	move.w	14(%sp),%d1		| b.lo
	move.w	%d0,%d2
	mulu.w	%d1,%d2			| a.lo * b.lo
	mulu.w	8(%sp),%d1		| a.hi * b.lo
	mulu.w	12(%sp),%d0		| a.lo * b.hi
	add.w	%d1,%d0
	swap	%d0
	clr.w	%d0
	add.l	%d2,%d0
	move.l	(%sp)+,%d2
	rts
