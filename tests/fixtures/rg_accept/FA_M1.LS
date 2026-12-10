/PROG  FA_M1
/ATTR
OWNER		= MNEDITOR;
COMMENT		= "FA_M1";
PROG_SIZE	= 0;
CREATE		= DATE 26-12-08  TIME 00:00:00;
MODIFIED	= DATE 26-12-08  TIME 00:00:00;
FILE_NAME	= ;
VERSION		= 0;
LINE_COUNT	= 2;
MEMORY_SIZE	= 0;
PROTECT		= READ_WRITE;
TCD:  STACK_SIZE	= 0,
      TASK_PRIORITY	= 50,
      TIME_SLICE	= 0,
      BUSY_LAMP_OFF	= 0,
      ABORT_REQUEST	= 0,
      PAUSE_REQUEST	= 0;
DEFAULT_GROUP	= 1,*,*,*,*;
CONTROL_CODE	= 00000000 00000000;
/APPL
  SPOT : TRUE ; 
  SPOT Welding Equipment Number : 1 ; 
/MN
   1:  J P[2] 100% FINE    ;
   2:  L P[4] 200mm/sec FINE    ;
/POS
P[1]{
   GP1:
	UF : 0, UT : 1,
   CONFIG : 'N U T, 0, 0, 0',
	J1 =     0.000 deg,
	J2 =     0.000 deg,
	J3 =     0.000 deg,
	J4 =     0.000 deg,
	J5 =     0.000 deg,
	J6 =     0.000 deg

P[2]{
   GP1:
	UF : 0, UT : 1,
   CONFIG : 'N U T, 0, 0, 0',
	J1 =    30.000 deg,
	J2 =     0.000 deg,
	J3 =     0.000 deg,
	J4 =     0.000 deg,
	J5 =     0.000 deg,
	J6 =     0.000 deg
};

P[3]{
   GP1:
	UF : 0, UT : 1,		CONFIG : 'N U T, 0, 0, 0',
	X =   465.000  mm,	Y =     0.000  mm,	Z =   115.000  mm,
	W =  -180.000 deg,	P =   -90.000 deg,	R =     0.000 deg
};

P[4]{
   GP1:
	UF : 0, UT : 1,		CONFIG : 'N U T, 0, 0, 0',
	X =   665.000  mm,	Y =     0.000  mm,	Z =   115.000  mm,
	W =  -180.000 deg,	P =   -90.000 deg,	R =     0.000 deg
};

/END
