// Overdrive: op-amp gain stage with diode clipping
// Faust model written by BetterSPICE 1.3.0 (bspice export-faust, method dk).
// Circuit file: overdrive-diode-clipping-stage.bsc
//
// The circuit as a state-space system around its nonlinear parts (nodal DK method, trapezoidal
// rule): 1 state, 1 port voltage solved by 5 Newton iterations per sample from a bound on the port voltage
// (the fewest that stay within 1e-6 of the converged model on the circuit's own input, from 0.03 to 10 times its level).
// Nonlinear parts: D1+D2 (diode)
// Linearized at the operating point: U1
// Signal level: 1.0 is 1 V. The inputs are the source voltages less their DC value, the outputs
// have their DC value removed, and the program starts at the operating point:
//   input 0: VI (DC 0 V)
//   output 0: V(OUT) (DC 0 V)
// Sample rates: 96000 Hz (another rate takes the nearest set, and its frequencies scale with it).
// Compile with -double.

declare name "Overdrive: op-amp gain stage with diode clipping";
declare bspice_version "1.3.0";
declare bspice_method "dk";
declare bspice_source "overdrive-diode-clipping-stage.bsc";
declare bspice_sr "96000";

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

NI = 5; // Newton iterations per sample, after the start

// the inverse of the exponential continued as its tangent above 80: the x of exl(x) = y, for y >= 1
xli(y) = select2(y > 5.54062238439351e34, log(y), 7.9e1 + y/5.54062238439351e34);

// one sample: states x, port voltages w (less their operating point) and inputs u in;
// the next states, port voltages and the outputs out
dkstep(x0, w0, u0) = xn0, wn0, y0
with {
    p0 = 0.0 - 7.73420866157214e-1*x0 - 1.2655069329273875e1*u0;
    nwt(v0, lo, hi, _q0) = vb0, lo1, hi1, f0 - j0_0*d0
    with {
        qv = fq(v0);
        jv = fj(v0);
        f0 = qv : ba.selector(0, 1);
        j0_0 = jv : ba.selector(0, 1);
        b0_0 = v0 - p0 + 6.131630152514292e4*f0;
        a0_0_0 = 1.0 + 6.131630152514292e4*j0_0;
        d0 = (b0_0) / a0_0_0;
        lo1 = select2(b0_0 > 0.0, v0, lo);
        hi1 = select2(b0_0 > 0.0, hi, v0);
        vn0 = v0 - d0;
        vb0 = select2((vn0 < lo1) | (vn0 > hi1), vn0, 0.5*(lo1 + hi1));
    };
    // the start: the port voltage bounded by |p| and by the current the resistance it sees lets through the
    // paths that conduct for the sign of p, and the bracket [0, start] of the answer
    rbd = 0.0 - (0.0 - 6.131630152514292e4);
    ap0 = abs(p0);
    bp0 = min(ap0, 2.5864917007157463e-2*xli(3.0 + ap0*1.0e14/rbd));
    bn0 = min(ap0, 2.5864917007157463e-2*xli(3.0 + ap0*1.0e14/rbd));
    vst = select2(p0 >= 0.0, 0.0 - bn0, bp0);
    lo0 = select2(p0 >= 0.0, vst, 0.0);
    hi0 = select2(p0 >= 0.0, 0.0, vst);
    vs = (vst, lo0, hi0, 0.0) : seq(i, NI, nwt);
    v0 = vs : ba.selector(0, 4);
    q0 = (vs : ba.selector(3, 4));
    wn0 = v0;
    xn0 = 0.0 - 1.898416406548653e-1*x0 + 1.325618515588303e1*u0 + 5.9478825997756794e4*q0;
    y0 = 8.09771646866603e-1*x0 + 1.3249857587749746e1*u0 + 5.949816769682463e4*q0;
};

process = dkstep ~ si.bus(2) : si.block(2), si.bus(1);
