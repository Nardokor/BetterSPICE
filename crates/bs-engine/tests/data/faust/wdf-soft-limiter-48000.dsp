// Diode limiter protecting an audio input
// Faust model written by BetterSPICE 1.3.0 (bspice export-faust, method wdf).
// Circuit file: diode-soft-limiter.bsc
//
// The circuit as a wave digital filter (wdmodels.lib, capacitors and inductors by the bilinear transform):
// a tree of series and parallel adaptors under the root D1+D2, solved in closed form by the
// Wright omega function.
// Signal level: 1.0 is 1 V. The circuit has no DC: the program starts at rest.
//   input 0: VI
//   output 0: V(OUT)
// Any sample rate (wdmodels.lib reads ma.SR). Compile with -double.

declare name "Diode limiter protecting an audio input";
declare bspice_version "1.3.0";
declare bspice_method "wdf";
declare bspice_source "diode-soft-limiter.bsc";

import("stdfaust.lib");

// the Wright omega function, the w of w + log(w) = x: a cubic start and a Newton step, then two steps of
// order 4 (as wdmodels.lib)
omega(x) = select2(x < -37.0, w0 : rf : rf, w0)
with {
    y = select2(x < -3.34145955276862, select2(x < 8.0, x - log(max(x, 1e-10)), 6.313183464296682e-1 + x*(3.631952663804445e-1 + x*(4.775931364975583e-2 - x*1.3142931498778e-3))), 0.0);
    w0 = y - (y - exp(x - y))/(y + 1.0);
    rf(w) = w*(1.0 + r*(q - r)/((1.0 + w)*(q - 2.0*r)))
    with {
        r = x - w - log(w);
        q = 2.0*(1.0 + w)*(1.0 + w + 2.0*r/3.0);
    };
};

// the root: D1+D2, v + R q(v) = a solved in closed form (the diodes that conduct for the sign of a)
dioderoot = case {
    (0) => b1
    with {
        b1(R1, a1) = 2.0*v - a1
        with {
            gom = 1.0 + R1*2.0e-12;
            oms(p, isat, vte, oth) = pp/gom - vte*omega(log(R1*isat/(gom*vte)) + pp/(gom*vte))
            with {
                pp = p + R1*(isat - oth);
            };
            v = select2(a1 >= 0.0, 0.0 - oms(0.0 - a1, 1.0e-14, 2.5864917007157463e-2, 1.0e-14), oms(a1, 1.0e-14, 2.5864917007157463e-2, 1.0e-14));
        };
    };
    (1) => !, !;
    (2) => 0;
};

// the circuit as a wave digital filter (wdmodels.lib), u0 the input source's voltage
wdf(u0) = wd.buildtree(tree)
with {
    tree = rt : (n3 : ((n2 : n0), n1));
    rt(i) = dioderoot(i);
    n0(i) = wd.resistor(i, 1.0e3); // R1
    n1(i) = wd.resistor_Vout(i, 1.0e12); // probe OUT
    n2(i) = wd.seriesVoltage(i, (0.0 - u0)); // the input source
    n3(i) = wd.parallel(i);
};

process = wdf;
