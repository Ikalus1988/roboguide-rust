/PROG RGX_SYNTH
/ATTR
OWNER		= MNEDITOR;
COMMENT		= "synthetic: L + C only (no vendor data)";
/MN
   1:  L P[1] 200mm/sec FINE    ;
   2:  L P[2] 200mm/sec FINE    ;
   3:  C P[3]
   4:  C P[4] 100mm/sec FINE    ;
   5:  END
/POS
P[1]{
   GP1:
	UF : 0, UT : 1,		CONFIG : 'N U T, 0, 0, 0',
	X =   465.000  mm,	Y =     0.000  mm,	Z =   365.000  mm,
	W =  -180.000 deg,	P =   -90.000 deg,	R =     0.000 deg
};
P[2]{
   GP1:
	UF : 0, UT : 1,		CONFIG : 'N U T, 0, 0, 0',
	X =   665.000  mm,	Y =     0.000  mm,	Z =   365.000  mm,
	W =  -180.000 deg,	P =   -90.000 deg,	R =     0.000 deg
};
P[3]{
   GP1:
	UF : 0, UT : 1,		CONFIG : 'N U T, 0, 0, 0',
	X =   615.000  mm,	Y =    50.000  mm,	Z =   365.000  mm,
	W =  -180.000 deg,	P =   -90.000 deg,	R =     0.000 deg
};
P[4]{
   GP1:
	UF : 0, UT : 1,		CONFIG : 'N U T, 0, 0, 0',
	X =   565.000  mm,	Y =     0.000  mm,	Z =   365.000  mm,
	W =  -180.000 deg,	P =   -90.000 deg,	R =     0.000 deg
};
/END
