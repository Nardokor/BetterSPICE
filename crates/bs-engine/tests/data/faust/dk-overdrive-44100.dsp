// Overdrive: op-amp gain stage with diode clipping
// Faust model written by BetterSPICE 1.2.0 (bspice export-faust, method dk).
// Circuit file: overdrive-diode-clipping-stage.bsc
//
// The circuit as a state-space system around its nonlinear parts (nodal DK method, trapezoidal
// rule): 1 state, 1 port voltage solved by 17 Newton iterations per sample
// (the fewest that stay within 1e-6 of the converged model on the circuit's own input).
// Nonlinear parts: D1+D2 (diode)
// Linearized at the operating point: U1
// Signal level: 1.0 is 1 V. The inputs are the source voltages less their DC value, the outputs
// have their DC value removed, and the program starts at the operating point:
//   input 0: VI (DC 0 V)
//   output 0: V(OUT) (DC 0 V)
// Sample rates: 44100 Hz (another rate takes the nearest set, and its frequencies scale with it).
// Compile with -double.

declare name "Overdrive: op-amp gain stage with diode clipping";
declare bspice_version "1.2.0";
declare bspice_method "dk";
declare bspice_source "overdrive-diode-clipping-stage.bsc";
declare bspice_sr "44100";

import("stdfaust.lib");

// port currents q(v) and their Jacobian dq/dv
fq(v0) = (((1.0e-14*(select2((8.0e1 - t0) >= 0.0, (5.54062238439351e34*((-7.9e1) + t0)), exp(t0)) + (-1.0))) + (1.0e-12*v0)) - ((1.0e-14*(select2((8.0e1 - t2) >= 0.0, (5.54062238439351e34*((-7.9e1) + t2)), exp(t2)) + (-1.0))) + (1.0e-12*t1)))
with {
    t0 = (v0/2.5864917007157463e-2);
    t1 = (0.0 - v0);
    t2 = (t1/2.5864917007157463e-2);
};
fj(v0) = (((1.0e-14*select2((8.0e1 - t0) >= 0.0, 2.1421380872245915e36, (exp(t0)*3.866240899683827e1))) + 1.0e-12) - ((1.0e-14*select2((8.0e1 - t1) >= 0.0, (-2.1421380872245915e36), (exp(t1)*(-3.866240899683827e1)))) + (-1.0e-12)))
with {
    t0 = (v0/2.5864917007157463e-2);
    t1 = ((0.0 - v0)/2.5864917007157463e-2);
};

NI = 17; // Newton iterations per sample

// junction voltage limiting of a Newton step from vo to vn (ngspice DEVpnjlim)
pnj(vt, vc, vo, vn) = select2(fwd, select2(vn < 0.0, vn, select2(vn < ar, vn, ar)), lim)
with {
    fwd = (vn > vc) & (abs(vn - vo) > 2.0*vt);
    arg = 1.0 + (vn - vo)/vt;
    lim = select2(vo > 0.0, vt*log(vn/vt), select2(arg > 0.0, vc, vo + vt*log(arg)));
    ar = select2(vo > 0.0, 2.0*vo - 1.0, 0.0 - vo - 1.0);
};
// forward limiting on either side of 0 (diodes both ways between the same nodes)
pnf(vt, vc, vo, vn) = select2((vn > vc) & (abs(vn - vo) > 2.0*vt), vn, select2(vo > 0.0, vt*log(vn/vt), select2(arg > 0.0, vc, vo + vt*log(arg))))
with {
    arg = 1.0 + (vn - vo)/vt;
};
pnjs(vt, vc, vo, vn) = select2(vn >= 0.0, 0.0 - pnf(vt, vc, 0.0 - vo, 0.0 - vn), pnf(vt, vc, vo, vn));

// one sample: states x, port voltages w (less their operating point) and inputs u in;
// the next states, port voltages and the outputs out
dkstep(x0, w0, u0) = xn0, wn0, y0
with {
    p0 = 0.0 - 4.549146729518458e-1*x0 - 1.6203589507221256e1*u0;
    nwt(v0, _q0) = pnjs(2.5864917007157463e-2, 7.302894635903548e-1, v0, v0 - d0), f0 - j0_0*d0
    with {
        qv = fq(v0);
        jv = fj(v0);
        f0 = qv : ba.selector(0, 1);
        j0_0 = jv : ba.selector(0, 1);
        b0_0 = v0 - p0 + 7.72380627054319e4*f0;
        a0_0_0 = 1.0 + 7.72380627054319e4*j0_0;
        d0 = (b0_0) / a0_0_0;
    };
    vs = (w0, 0.0) : seq(i, NI, nwt);
    v0 = vs : ba.selector(0, 2);
    q0 = (vs : ba.selector(1, 2));
    wn0 = v0;
    xn0 = 0.0 - 5.234768788798363e-1*x0 + 1.6973260051667626e1*u0 + 7.615687087621752e4*q0;
    y0 = 4.7629566258058254e-1*x0 + 1.6965158214060654e1*u0 + 7.61682516525872e4*q0;
};

process = dkstep ~ si.bus(2) : si.block(2), si.bus(1);
