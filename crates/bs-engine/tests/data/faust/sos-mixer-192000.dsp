// Three-input audio mixer (inverting summing amplifier)
// Faust model written by BetterSPICE 1.3.0 (bspice export-faust, method sos).
// Circuit file: audio-mixer-three-inputs.bsc
//
// The small-signal transfer from each input to each output at the operating point, as a cascade
// of second-order sections. The coefficients are analog: fi.tf2s and fi.tf1s apply the bilinear
// transform at the running sample rate, prewarped at each section's natural frequency.
// Signal level: 1.0 is 1 V. Poles and zeros above 20 kHz are replaced by their low-frequency
// value, so the model is meant for sample rates of 40 kHz and above. Compile with -double when a
// section sits far below the sample rate (a few Hz at 96 kHz).
//
// Linearized at the operating point: U1

declare name "Three-input audio mixer (inverting summing amplifier)";
declare bspice_version "1.3.0";
declare bspice_method "sos";
declare bspice_source "audio-mixer-three-inputs.bsc";
declare bspice_fmax "20000";

import("stdfaust.lib");

// V(OUT)/V(V1): 1 pole and 1 zero, 1 pole and 1 zero above 20 kHz folded into the gain, self check 3.8e-16
h_V1_OUT = *(-9.999598016138633e-1);

// V(OUT)/V(V2): 1 pole and 1 zero, 1 pole and 1 zero above 20 kHz folded into the gain, self check 3.8e-16
h_V2_OUT = *(-9.999598016138633e-1);

// V(OUT)/V(V3): 1 pole and 1 zero, 1 pole and 1 zero above 20 kHz folded into the gain, self check 3.8e-16
h_V3_OUT = *(-9.999598016138633e-1);

process(x_V1, x_V2, x_V3) = (x_V1 : h_V1_OUT) + (x_V2 : h_V2_OUT) + (x_V3 : h_V3_OUT);
