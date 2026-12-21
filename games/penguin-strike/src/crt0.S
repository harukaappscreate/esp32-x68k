| Startup code: runs at $10000 in supervisor mode.
| Copyright (c) 2026 haruka_apps. MIT License.

	.section .text.start,"ax"
	.globl	_start
_start:
	lea	__stack_top,%sp
	lea	__bss_start,%a0
	lea	__bss_end,%a1
1:	cmpa.l	%a1,%a0
	bcc.s	2f
	clr.l	(%a0)+
	bra.s	1b
2:	jsr	main
3:	bra.s	3b
