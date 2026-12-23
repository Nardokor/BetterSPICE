// Device reference, extended library part C: logic families, interface chips, analog switches, batteries and board
// parts, analog building blocks, modules, controller ICs and chips.
import { tbl, k, note, bullets, example, params, esc, ref, code } from '../lib.mjs';
import { facts } from './devices-ext-a.mjs';

const D = 'Default, inspector, part file';
const F = 'File or All parameters';
const L = 'Live slider';

// ------------------------------------------------------------------ logic families (in the digital chapter)
export const digitalExt = () => `
<h3>Logic families</h3>
<p>The 74xx and 4000-series parts and the single gates with supply pins take their thresholds, output drive, delay and supply current from a logic family, chosen with the <b>family</b> parameter. Their outputs are driven from their own VCC and GND pins, so a weak supply or a long line shows up as it would on a board, and a supply outside the family's range warns <code>W_SUPPLY</code>.</p>
${tbl(['Family', 'Supply', 'Input low / high', 'Output R high / low', 'Edge', 'Delay', 'Quiescent', 'Inputs above VCC'], [
  ['<code>hc</code> (default)', '2 to 6 V', '0.3 / 0.7 VCC', '50 / 40 Ω', '6 ns', '9 ns', '2 µA', 'clamped'],
  ['<code>hct</code>', '4.5 to 5.5 V', '0.8 / 2.0 V', '50 / 40 Ω', '6 ns', '12 ns', '2 µA', 'clamped'],
  ['<code>ahc</code>', '2 to 5.5 V', '0.3 / 0.7 VCC', '25 / 20 Ω', '3 ns', '5 ns', '2 µA', 'clamped'],
  ['<code>lvc</code>', '1.65 to 5.5 V', 'below 2.7 V: 0.35 / 0.65 VCC, else 0.8 / 2.0 V', '15 / 12 Ω', '2 ns', '4 ns', '1 µA', 'tolerant'],
  ['<code>cd4000</code>', '3 to 18 V', '0.3 / 0.7 VDD', '500 Ω at 5 V', '50 ns', '100 ns', '1 µA', 'clamped'],
  ['<code>ls</code>', '4.75 to 5.25 V', '0.8 / 2.0 V', '100 / 25 Ω', '8 ns', '10 ns', '4 mA', 'tolerant'],
])}
<p>Drive, edge and delay are taken at 5 V for parts with supply pins. Inputs have 3.5 pF and, unless the family is tolerant, clamp diodes to VCC and GND. Schmitt inputs (the 14 and 1G14, and the buf_st and inv_st gates, or any part with <code>schmitt</code> = 1) have a hysteresis of 0.15 VCC. Output changes come tpd after the input, and a glitch shorter than tpd is swallowed (inertial delay). Below the family's minimum supply the outputs release.</p>
${params([['Logic family', 'family', '', 'hc (cd4000 for 4017, 4040, 4060, 4511)', 'hc, hct, ahc, lvc, cd4000, ls', D, ''], ['Propagation delay', 'tpd', 's', 'from the family', '≥ 0', D, ''], ['Supply (gates without supply pins)', 'vcc', 'V', '5', '> 0', D, ''], ['Open drain', 'od', '0 / 1', '0', '', D, 'Outputs have no high side.'], ['Schmitt inputs', 'schmitt', '0 / 1', '0', '', D, '']])}
<h3>Single gates</h3>
${facts('gate', 'U', 'buf, inv, buf_st, inv_st: in, out. tri_buf, tri_inv: in, oe (active low), out. 2-input: in1, in2, out. 3, 4 and 8-input: in1 …, out. Variants ending _p add VCC, GND.', 'and2 to and8, nand2 to nand8, or2 to or8, nor2 to nor8, xor2, xnor2, buf, inv, buf_st, inv_st, tri_buf, tri_inv, each also with _p', 'approximate')}
<p>Placed with ${k('Alt+G')}. Without _p the gate is powered from its <code>vcc</code> parameter and switches relative to ground, with no clamps and no supply current.</p>
<p>A vendor logic part without a gate of its own here runs live as a truth-table unit, <code>lut&lt;inputs&gt;x&lt;outputs&gt;</code> (1.3.0): the table, the delay and the edge time are measured on the vendor model. Open-drain and three-state outputs release the net where the table says. You do not place it from the library: it comes with the vendor part.</p>
<h3>74xx and 4000-series packages</h3>
${facts('logic', 'U', 'The package pins in order, VCC and GND included.', 'see the table', 'approximate')}
<p>Placed with ${k('Alt+L')}. Every package simulates its full function, with its pins in package order.</p>
${tbl(['Variant', 'Function', 'Notes'], [
  ['00, 08, 32, 86', 'Quad 2-input NAND, AND, OR, XOR', ''], ['02', 'Quad 2-input NOR', ''], ['04, 14', 'Hex inverter, hex Schmitt inverter', ''],
  ['u04', 'Hex unbuffered inverter (74HCU04)', 'A continuous high-gain stage (gain 20, rout 300 Ω) for crystal oscillators. Set from the file or an AI agent.'],
  ['125', 'Quad tri-state buffer', 'nOE active low.'], ['74', 'Dual D flip-flop with preset and clear', 'Clocks on the rising edge.'],
  ['138', '3-to-8 decoder', 'Enabled with G1 high, nG2A and nG2B low. Outputs active low.'], ['151', '8-to-1 multiplexer', 'Y and nW.'], ['157', 'Quad 2-to-1 multiplexer', ''],
  ['161', '4-bit synchronous counter', 'Asynchronous clear, synchronous load, ENP and ENT, ripple carry.'], ['164', '8-bit serial-in parallel-out shift register', 'Data = A AND B.'],
  ['165', '8-bit parallel-in serial-out shift register', ''], ['244', 'Octal buffer, two enables', ''], ['245', 'Octal bus transceiver', 'DIR high: A to B.'],
  ['573', 'Octal transparent latch', ''], ['574', 'Octal D flip-flop', ''], ['595', '8-bit shift register with output latch', 'SRCLK shifts, RCLK latches, QH\' cascades.'],
  ['123', 'Dual retriggerable monostable', 'The pulse width follows the external R and C, about 0.45 RC.'],
  ['4017', 'Decade counter (Johnson)', 'CO high for counts 0 to 4.'], ['4040', '12-stage ripple counter', 'Counts on the falling edge.'],
  ['4060', '14-stage counter with oscillator', 'An RC or crystal around PHI, PHO and PHOB oscillates.'], ['4511', 'BCD to 7-segment latch and decoder', 'Blanks above 9.'],
  ['1g00, 1g08, 1g32, 1g86', 'Single NAND, AND, OR, XOR (SOT-23-5)', ''], ['1g04, 1g14', 'Single inverter, Schmitt inverter', ''], ['1g125', 'Single tri-state buffer', ''],
])}
${example('Shift out a byte', ['Open <b>Counters and registers</b>, a 74HC595 example, or wire a ctrl block to SER, SRCLK and RCLK of a 595 with LEDs on QA to QH.', 'Open the logic analyzer and add QA to QH.'], 'Each SRCLK edge shifts a bit in, and the LEDs change all at once on the RCLK edge.')}
`;

// ------------------------------------------------------------------ interface, analog switches, chips
export const iface = () => `
<h3>Level translators</h3>
${facts('lvlshift', 'U', '1t45: VCCA, GND, A, B, DIR, VCCB. 2t45: 8 pins. txs2: VCCA, VCCB, OE, GND, A1, A2, B1, B2. txs8: 20 pins.', '1t45, 2t45 (direction pin), txs2, txs8 (automatic direction)', 'approximate')}
<p>The 1T45 and 2T45 buffer in the direction set by DIR, each side powered by its own supply. The TXS types have pull-ups on both sides and a pass transistor: whichever side is pulled low pulls the other low, which works for I²C and other open-drain buses.</p>
${params([['Propagation delay', 'tpd', 's', '5 ns', '≥ 0', D, '1t45, 2t45.'], ['Pull-up resistance', 'r_pu', 'Ω', '10 kΩ', '> 0', D, 'TXS, each side.']])}
<h3>RS-485, CAN and RS-232 transceivers</h3>
${facts('rs485', 'U', 'RO, nRE, DE, DI, GND, A, B, VCC', 'none (MAX485 class)', 'approximate')}
${params([['Differential output', 'vod', 'V', '2.0', '> 0', D, ''], ['Driver output resistance', 'rout', 'Ω', '25', '> 0', D, ''], ['Receiver hysteresis', 'vth', 'V', '0.2', '> 0', D, ''], ['Input resistance', 'rin', 'Ω', '12 kΩ', '> 0', D, ''], ['Delay', 'tpd', 's', '50 ns', '≥ 0', D, ''], ['Fail-safe', 'failsafe', '0 / 1', '0', '', D, 'An idle bus reads 1.']])}
${facts('can', 'U', '5v: TXD, GND, VCC, RXD, VREF, CANL, CANH, S. 3v3: D, GND, VCC, R, VREF, CANL, CANH, RS.', '5v (TJA1050), 3v3 (SN65HVD230)', 'approximate')}
${params([['Dominant differential voltage', 'v_dom', 'V', '2.0', '> 0', D, ''], ['Recessive bias resistance', 'rin', 'Ω', '25 kΩ', '> 0', D, ''], ['Receiver threshold', 'vth', 'V', '0.7', '> 0', D, ''], ['Delay', 'tpd', 's', '100 ns', '≥ 0', D, '']])}
${facts('rs232', 'U', 'C1+, V+, C1-, C2+, C2-, V-, T2OUT, R2IN, R2OUT, T2IN, T1IN, R1OUT, R1IN, T1OUT, GND, VCC', 'max232, max3232', 'approximate')}
<p>V+ and V- come from an internal charge pump, so the pump capacitors aren’t needed in the simulation. Drivers invert and swing to about V+ - 1 V and V- + 1 V.</p>
${params([['Charge pump voltage', 'v_pump', 'V', '0 (2 VCC - 1)', '> 0', D, ''], ['Pump output resistance', 'rout_pump', 'Ω', '200', '> 0', D, ''], ['Receiver input resistance', 'rin', 'Ω', '5 kΩ', '> 0', D, ''], ['Receiver threshold', 'vth', 'V', '1.3 (± 0.25)', '> 0', D, '']])}
<h3>Digital isolators</h3>
${facts('isolator', 'U', '2ch: VCC1, INA, INB, GND1, GND2, OUTB, OUTA, VCC2. 4ch: 13 pins with EN2. i2c: VCC1, SDA1, SCL1, GND1, GND2, SCL2, SDA2, VCC2.', '2ch, 4ch, i2c', 'approximate')}
<p>Side 2 follows side 1 after tpd, each side powered by its own supply, with no connection across the barrier. The I²C variant passes both lines both ways as open drain.</p>
${params([['Delay', 'tpd', 's', '10 ns', '≥ 0', D, ''], ['Supply current per side', 'icc', 'A', '1.5 mA', '≥ 0', D, '']])}
<h3>Analog switches and multiplexers</h3>
${facts('amux', 'U', '1x8 (4051): Y0 … Y7, Z, S0 … S2, EN, VDD, VSS, VEE. 1x4, 1x16 (4067), 2x4 (4052), 3x2 (4053), spst_quad (4066), spst, spdt, dual_spdt.', '1x8, 1x4, 1x16, 2x4, 3x2, spst_quad, spst, spdt, dual_spdt', 'approximate')}
<p>The select pins choose the channel joined to the common pin, with break-before-make, an on-resistance that depends on the supply and the signal, capacitances and charge injection. EN is active low unless en_high is set. The family sets the logic thresholds: use cd4000 for the CD405x and 4066.</p>
${params([['On resistance', 'ron', 'Ω', '100', '> 0', D, 'At ron_vdd.'], ['Off resistance', 'roff', 'Ω', '1 GΩ', '> 0', D, ''], ['Supply for ron', 'ron_vdd', 'V', '5', '> 0', D, 'ron scales with (ron_vdd / supply)<sup>0.8</sup>.'], ['Ron flatness', 'ron_flat', '', '0.3', '≥ 0', D, 'Signal dependence.'], ['Switching time', 'tsw', 's', '100 ns', '> 0', D, ''], ['Break-before-make', 't_bbm', 's', '10 ns', '≥ 0', D, ''],
  ['Channel / common capacitance', 'cs, cd', 'F', '5 pF, 25 pF', '≥ 0', D, ''], ['Charge injection', 'qinj', 'C', '2 pC', 'any', D, ''], ['Supply current', 'icc', 'A', '1 µA', '≥ 0', D, ''], ['EN active high', 'en_high', '0 / 1', '0', '', D, ''], ['Normally closed', 'nc', '0 / 1', '0', '', D, 'spst.'], ['Logic family', 'family', '', 'hc', '', D, '']])}
<h3>Microcontrollers</h3>
${facts('mcu', 'U', 'generic: the pins you declare in the code, else the pins named in pinout. atmega328p_tqfp32, attiny85_dip8, stm32f103c8_lqfp48: the package pins.', 'generic, atmega328p_tqfp32, attiny85_dip8, stm32f103c8_lqfp48', 'behavioural, runs your program')}
<p>A microcontroller runs the program on its <b>Code</b> tab, in a small language made for pins: GPIO, ADC, DAC, PWM, UART, I²C, SPI and CAN. Each pin or bus you declare is added to the chip. ${ref('mcu')} describes the language, every peripheral and the warnings. Without a program the chip only draws its supply current (10 mA by default), its pins are inputs with clamp diodes, and the generic variant has just VDD and GND. A program that contains <code>fn name(</code> is the old control-block script and runs with a <b>pinmap</b>, as in ${ref('ctrl')}:</p>
${code(`"pinmap": { "PA0": "ain0", "PA1": "ain1", "PB0": "out0", "PB1": "out1" }`)}
<p>The parameters are in ${ref('mcu#Parameters')}. For a chip without a program, <b>gpio</b> sets the mode of each pin: <code>PB0=out1 PB1=pwm:1000:0.25 PA0=in_pu</code>.</p>
<h3>Chips and displays</h3>
${facts('chip, display', 'U, DS', 'chip: generic (any pins, named from pinout), eeprom, spi_flash, rtc, i2c_dev, spi_dev, usb_uart. display: hd44780, oled_i2c, oled_spi, tft_spi, epaper.', 'as listed', 'every variant works: eeprom, spi_flash, rtc, i2c_dev, spi_dev and usb_uart talk on their bus, generic is an IC box you can open as a subcircuit, and the displays decode what they are sent')}
<p>Five chips answer a microcontroller: <code>eeprom</code> (24C02, I²C at 0x50), <code>spi_flash</code> (W25Q, JEDEC id, read, page program, sector erase), <code>rtc</code> (DS1307, I²C at 0x68, BCD time that counts simulated time), and the configurable <code>i2c_dev</code> and <code>spi_dev</code> (below). ${ref('mcu#Memory, flash and RTC chips')} lists their commands. The displays decode what’s written to them: the HD44780 shows its text on the symbol, the SSD1306 OLED takes I²C or SPI, and the ILI9341 TFT and the e-paper take SPI. A display adds its backlight LED (vf_bl 3.1 V).</p>
<h4>USB-UART bridge</h4>
<p>The <code>usb_uart</code> variant is a CH340C-class USB-to-UART bridge (SOP-16: GND, TXD, RXD, V3, UD+, UD−, NC1, NC2, CTS, DSR, RI, DCD, DTR, RTS, R232, VCC). Its UART side is real. Its USB side is the <b>Console</b>: what the chip receives on RXD shows there as text, and text you type in the Console goes out on TXD. It’s how a program running on a microcontroller talks to the PC (${ref('mcu#UART')}).</p>
${bullets([
  '<b>TXD</b> idles high and sends each byte as an 8N1 frame at <b>baud</b>, push-pull from VCC behind 50 Ω with 20 ns edges. The bit times are exact.',
  '<b>RXD</b> has a 50 kΩ pull-up and thresholds at 0.3 and 0.4 of VCC. A start edge is found as an event and every bit is sampled in the middle. Each byte received becomes Console text: a line feed ends a line, a carriage return is dropped, a partial line is shown after 5 idle byte times or at 120 characters, and other control bytes show as <code>\\xNN</code>.',
  '<b>Send:</b> the <b>send</b> text goes out at <b>send_at</b> once the chip is powered, and again whenever you change it while the circuit runs (a rebuild doesn’t send it twice). Escapes: <code>\\n</code> <code>\\r</code> <code>\\t</code> <code>\\\\</code> <code>\\xNN</code>.',
  '<b>DTR#</b> and <b>RTS#</b> are outputs, high until <b>dtr</b> or <b>rts</b> is 1, which drives the pin low, as a terminal does when it opens the port. Through 100 nF, DTR resets an Arduino. <b>CTS#</b>, <b>DSR#</b>, <b>RI#</b> and <b>DCD#</b> have 50 kΩ pull-ups. With <b>flow</b> at 1, TXD waits while CTS# is high.',
  '<b>V3</b> is the internal 3.3 V regulator output when VCC is 5 V (give it a decoupling capacitor to GND). It only sources: tied to a 3.3 V VCC it carries nothing. Below 2.5 V on VCC the chip sends and receives nothing.',
  'A stop bit that is low on RXD is a framing error. The sender\’s baud rate differs from the chip\’s, so the chip warns <code>W_UART</code> once. More than 4096 bytes waiting to be sent warn <code>W_UART</code> too, and the rest are dropped.',
])}
${params([['Supply current', 'idd', 'A', '1 mA', '≥ 0', D, ''], ['Baud rate', 'baud', 'baud', '115200', '300 to 3 000 000', D, '8N1, the same on both sides.'], ['Text to send on TXD', 'send', 'text', 'empty', '', D, 'Sent at send_at, and again whenever it changes.'], ['Send start time', 'send_at', 's', '1 ms', '≥ 0', F, ''], ['Console line ending', 'eol', '', 'lf', 'lf, cr, crlf, none', D, 'Added to text typed in the Console input.'], ['DTR asserted', 'dtr', '0 / 1', '0', '', L, 'Live toggle.'], ['RTS asserted', 'rts', '0 / 1', '0', '', L, 'Live toggle.'], ['Hardware flow control', 'flow', '0 / 1', '0', '', F, 'TXD waits while CTS# is high.']])}
<p>Live values: <b>rx_bytes</b>, <b>tx_bytes</b> (bytes received and sent) and <b>tx_queued</b> (bytes waiting). The Console input bar and the way to use it are in ${ref('scope#Console')}.</p>
<h4>I²C and SPI register devices</h4>
<p><code>i2c_dev</code> (VDD, GND, SCL, SDA, INT, ADDR) and <code>spi_dev</code> (VDD, GND, SCK, MOSI, MISO, CS, INT) stand in for any sensor or peripheral that is a block of 8-bit registers: a temperature sensor, an accelerometer, an ADC, a port expander. You give the register map. The chip answers a microcontroller (${ref('mcu#Memory, flash and RTC chips')}) or any bus you drive yourself.</p>
${bullets([
  '<b>Register map:</b> <b>regs</b> sets the starting values as register=value pairs, hex or decimal: <code>0x00=0x12 0x01=0x34</code>. Registers not listed start at 0. <b>ro</b> lists read-only registers or ranges (<code>0x00 0x10-0x13</code>): writes to them are acknowledged and ignored. After each byte the register pointer moves to the next register, and it wraps after <b>size</b> registers (256 for I²C, 128 for SPI).',
  '<b>A live reading:</b> with <b>value_reg</b> set, <b>value</b> × <b>scale</b>, rounded, sits in <b>value_bytes</b> (1 or 2) read-only registers from value_reg, most significant byte first, two’s complement when negative. Drag <b>value</b> while the circuit runs, as you would turn up the heat on a sensor. A TMP102 is <code>value_reg</code> 0 and <code>scale</code> 16 (0.0625 °C per count).',
  '<b>INT</b> is open drain: it pulls low while value is at or above <b>int_above</b>, and stays released when int_above is empty. Give it a pull-up.',
  '<b>I²C:</b> the chip answers at <b>addr</b> (7 bit, 0x48 by default), or at addr + 1 with ADDR high, and doesn’t acknowledge any other address. The first data byte of a write sets the register pointer and the next bytes are written from there. A read returns the registers from the pointer, so a program writes the pointer, then reads, as with most sensors. SDA is open drain: SDA and SCL need pull-ups (2.2 kΩ to 10 kΩ).',
  '<b>SPI:</b> CS is active low, mode 0 by default (<b>cpol</b>, <b>cpha</b> choose modes 1 to 3). The first byte after CS falls is the command: bit 7 set reads, bit 7 clear writes, and bits 6 to 0 are the first register. Then data goes in (write) or comes out (read). MISO sends 0x00 during the command byte and is high impedance while CS is high, so several chips can share it.',
  'Inputs switch at 0.3 and 0.7 of VDD. The live values show the register pointer and the contents of registers 0x00 to 0x0F and of every listed register.',
])}
${params([['I²C address', 'addr', '', '72 (0x48)', '0 to 127', D, 'i2c_dev. ADDR high adds 1.'], ['Initial register values', 'regs', 'text', 'empty', '', D, 'register=value pairs.'], ['Read-only registers', 'ro', 'text', 'empty', '', D, 'Numbers or ranges.'], ['Number of registers', 'size', '', '256 / 128', '1 to 256', F, 'The pointer wraps here.'],
  ['Live reading', 'value', '', '0', 'any', L, 'Changes in place while running.'], ['Counts per unit', 'scale', '', '1', 'any', D, ''], ['Register of the reading', 'value_reg', '', 'none', '0 to 255', D, 'Empty: no reading.'], ['Reading width', 'value_bytes', 'bytes', '2', '1 or 2', D, ''],
  ['INT low at a reading of', 'int_above', '', 'never', 'any', D, ''], ['Clock idles high', 'cpol', '0 / 1', '0', '', D, 'spi_dev.'], ['Sample on the second edge', 'cpha', '0 / 1', '0', '', D, 'spi_dev.'], ['Supply current', 'idd', 'A', '1 mA', '≥ 0', D, '']])}
${example('Read a temperature sensor over I²C', ['Place a microcontroller, a chip (variant i2c_dev) with value_reg 0 and scale 16, and 4.7 kΩ pull-ups from SDA and SCL to VDD.', 'Give the microcontroller this program: <code>bus T i2c SDA SCL 400kHz</code>, then a loop of <code>send T 0x48 0</code>, <code>read T 0x48 2 into raw</code>, <code>print "counts" raw</code> and <code>wait 100ms</code>.', 'Run, then drag the chip’s <b>Live reading</b> from 25 to 30.'], 'The Console shows counts 400 (25 × 16), then 480 after you drag the reading.')}
<h4>Generic IC</h4>
<p>The <code>generic</code> variant is an IC box with any pins, named by <b>pinout</b> (name:side, as the Subcircuit / IC). The library now offers one <b>Generic IC</b> tile in its place (the Subcircuit / IC), and a circuit saved with the older box keeps it unchanged. It draws <b>idd</b> from each supply pin (a pin named VCC, VDD, V3, VBAT, AVDD, DVDD, VIN or V+) to the ground pin, and every other pin is a high-impedance input with clamp diodes and a 1 GΩ leak, so the board around it simulates. <b>pullups</b> lists pins that get 50 kΩ to the supply. To give it a behaviour, double-click it, or right-click it and choose <b>Edit subcircuit</b>: it becomes a sheet in place, with one sheet pin on each pin (the wiring stays connected) and one port per pin inside, and it opens in its own ↳ tab. Draw the inside there (${ref('sheets#Editing a subcircuit')}).</p>
`;

// ------------------------------------------------------------------ batteries, board parts, analog blocks, modules
export const board = () => `
<h3>Batteries and supercapacitors</h3>
${facts('battery', 'BT', '+, -', 'liion, lifepo4, nimh, alkaline, coin, leadacid, lipo_pack', 'approximate')}
<p>A battery with its chemistry's open-circuit voltage curve against state of charge, a series resistance and a polarisation R1-C1, and a state of charge that falls as it delivers charge. Drag <b>soc</b> to charge or discharge it at once. It warns when the terminal voltage falls below the cut-off.</p>
${tbl(['Chemistry', 'Cell voltage from empty to full'], [['Li-ion, LiPo pack', '3.0 V, 3.6 V at 20 %, 3.84 V at 60 %, 4.2 V'], ['LiFePO4', '2.5 V, 3.2 V, 3.31 V, 3.6 V'], ['NiMH', '1.0 V, 1.2 V, 1.26 V, 1.4 V'], ['Alkaline', '0.9 V, 1.2 V, 1.4 V, 1.6 V'], ['Coin (lithium)', '2.0 V, 2.8 V, 2.95 V, 3.2 V'], ['Lead-acid', '1.75 V, 1.95 V, 2.06 V, 2.15 V']])}
${params([['Cells in series', 'cells', '', '1 (lipo_pack 3)', '', D, ''], ['Capacity', 'capacity_ah', 'Ah', '2', '', D, ''], ['State of charge', 'soc', '0 to 1', '0.8', '', L, ''], ['Series resistance', 'r', 'Ω', '0.05 (coin 15)', '', D, ''], ['Polarisation', 'r1, c1', 'Ω, F', '0.02, 2000', '', D, 'Recovery after a load step.'], ['Fixed voltage', 'v', 'V', 'none', '', F, 'If set, a fixed EMF with no state of charge.']])}
${example('Watch a battery sag', ['Place a battery (liion) and a 4 Ω load. Probe the battery voltage.', 'Set the timebase to 1 s per second and run.'], 'The voltage steps down by I · r at once, then sags further over a minute as the polarisation charges, and recovers slowly when you remove the load.')}
<p>A supercapacitor (capacitor variant supercap) is a main ESR-C branch with a slower R2-C2 branch and optional leakage: <code>c</code> 1 F, <code>esr</code> 0.1 Ω, <code>r2</code> 10 x esr, <code>c2</code> 0.1 x c, <code>rleak</code> none.</p>
<h3>Board parts</h3>
${tbl(['Part', 'Type', 'Pins', 'Model and parameters (default)'], [
  ['Connector', '<code>conn</code> (J)', '1xN, 2xN, usb_c, usb_micro, usb_a, barrel, trs, trs_sw, rj45, sma, microsd, bat_holder, banana', 'No electrical element. It only connects its pins to their nets.'],
  ['Test point, mounting hole, fiducial', '<code>tp</code>, <code>mhole</code>, <code>fiducial</code>', 'one pin', 'No element.'],
  ['Net tie', '<code>net_tie</code> (NT)', 'a, b (variant 3: a, b, c)', 'Joins its nets into one.'],
  ['Jumper', '<code>jumper</code> (JP)', 'a, b (3way: a, b, c)', 'state (0 open, 1 closed, click to toggle), r (1 mΩ closed).'],
  ['Resistor network', '<code>rnet</code> (RN)', 'iso2, iso4, iso8: a1, b1, … bus4, bus8: com, r1 …', 'r (10 kΩ).'],
  ['Strain gauge', '<code>strain</code> (R)', 'a, b', 'R = r0 (1 + gf · strain · 10<sup>-6</sup>): r0 (350 Ω), gf (2), strain (0 µε, live).'],
  ['Ferrite bead', '<code>ferrite</code> (FB)', 'a, b', 'dcr in series with L, R and C set by z100 (600 Ω at 100 MHz), dcr (0.15 Ω), f_srf (1 GHz). Its impedance falls with DC current above irated (0.5 A).'],
  ['Feed-through capacitor', '<code>cap3</code> (C)', 'in, out, gnd', 'c (100 nF) to gnd, l_thru (2 nH), rdc (10 mΩ).'],
  ['Common-mode choke', '<code>cmc</code> (L)', 'a1, b1, a2, b2', 'Two coupled windings: l (1 mH), k (0.995), dcr (50 mΩ).'],
], 'blocks')}
<h3>Analog building blocks</h3>
${tbl(['Part', 'Type', 'Pins', 'What it does', 'Parameters (default)'], [
  ['Darlington array', '<code>darr</code> (U)', 'uln2003: in1 … in7, gnd, com, out7 … out1. uln2803: 8 channels', 'Real Darlington pairs with base resistors and clamp diodes to com.', 'rin (2.7 kΩ), imax (0.5 A, warns)'],
  ['556 dual timer', '<code>timer556</code> (U)', '14 pins', 'Two 555 timers sharing the supply.', 'none'],
  ['Dual potentiometer', '<code>pot_dual</code> (RV)', 'a1, b1, w1, a2, b2, w2', 'One wiper position moves both gangs.', 'r (10 kΩ), pos (0.5, live), r_end, variant lin or log'],
  ['Multi-winding transformer', '<code>xfmr_multi</code> (T)', 'ct: p1, p2, s1, sct, s2. ct_pri, dual, flyback, current', 'Coupled windings, every pair coupled by k.', 'lp (1 mH), ratio (1), ratio2, ratio_aux (0.2), n (100, current transformer), k (0.999, flyback 0.98), rp, rs'],
  ['Bridge sensor', '<code>bridge_sensor</code> (U)', 'exc+, exc-, out+, out-', 'Four resistors unbalanced by the measurand: V(out) = (sens · x + zero) mV/V x V(exc).', 'r_bridge (350 Ω), sens (2 mV/V), x (0 to 1 of full scale, live), zero (0)'],
  ['Analog sensor', '<code>asensor</code> (U)', 'VCC, GND, OUT', 'OUT = offset + sens · x, optionally ratiometric.', 'x (25, live), sens (10 mV per unit), offset (0), ratiometric (0), vcc_ref (5 V), rout (100 Ω), icc (60 µA), tau'],
  ['Instrumentation amplifier', '<code>inamp</code> (U)', 'rg: in+, in-, rg1, rg2, ref, out, v+, v-. fixed, diff: 6 pins', 'Gain 1 + 2 rf / Rg with the real external Rg, or a fixed gain. Offset and common-mode error (vcm / CMRR) are input referred; large steps slew at slew.', 'rf (24.7 kΩ), gain (1), gbw (1 MHz), slew (1.2 V/µs), vos (50 µV), cmrr_db (100), rail (1.2 V), iq (1.3 mA)'],
  ['Current-sense amplifier', '<code>csa</code> (U)', 'uni: IN+, IN-, OUT, VS, GND. bidir: plus REF. hs: plus REF1, REF2', 'OUT = gain · (V(IN+) - V(IN-) - vos) + reference, with bandwidth and output swing limits.', 'gain (50 V/V), bw (350 kHz), vos (100 µV), rail (30 mV), ib (75 µA)'],
  ['Hall current sensor', '<code>isense_hall</code> (U)', 'ip+, ip-, vcc, gnd, out, filt', 'ACS712 class: OUT = VCC/2 + sens · I, ratiometric.', 'sens (185 mV/A), r_ip (1.2 mΩ), bw (80 kHz)'],
  ['Analog multiplier', '<code>mult</code> (U)', 'x1, x2, y1, y2, z, w, v+, v-', 'AD633 class: W = (x1 - x2)(y1 - y2) / scale + z.', 'scale (10 V), bw (1 MHz)'],
  ['Audio amplifier', '<code>audioamp</code> (U)', 'btl, se, lm386', 'Bridge-tied, single-ended, or the LM386 with its gain pins (20 open, 200 with a capacitor). btl / se: SD low shuts the amplifier down (outputs high impedance); SD open is on (300 kΩ pull-up).', 'gain (20), iq (4 mA), rail (0.3 V)'],
  ['Digital potentiometer', '<code>digipot</code> (U)', 'updown (X9C103), spi (MCP4131), i2c', 'Wiper set by code. Up/down counts on nINC. SPI takes 16-bit frames. I2C (MCP4017 rheostat W to B) answers at addr 0x2F: a write sets the wiper, a read returns it, and it ACKs on SDA.', 'r (10 kΩ), steps (100, spi 129, i2c 128), code (50, live), r_w (75 Ω), addr (47, i2c)'],
  ['OTA', '<code>ota</code> (U)', 'in+, in-, iabc, out, v+, v-', 'LM13700 class: Iout = Iabc · tanh(Vin / 2 Vt); the output stays 0.8 V inside the rails.', 'rout (10 MΩ at Iabc = 500 µA, scaling as 1 / Iabc, so at Iabc = 0 the output leaks next to nothing)'],
], 'blocks')}
<h3>Sensor modules and RF parts</h3>
${tbl(['Part', 'Type', 'Pins', 'What it does', 'Parameters (default)'], [
  ['PIR motion module', '<code>pir</code> (U)', 'VCC, OUT, GND', 'OUT high (3.3 V) while motion is on and t_hold after.', 'motion (0, click), t_hold (2 s)'],
  ['Ultrasonic ranger', '<code>ultrasonic</code> (U)', 'VCC, TRIG, ECHO, GND', 'HC-SR04: after a 10 µs TRIG pulse, ECHO is high for 2 · dist / 343 m/s.', 'dist (0.5 m, live)'],
  ['Touch sensor IC', '<code>touch</code> (U)', 'Q, VSS, I, AHLB, VDD, TOG', 'TTP223: Q follows the touch, or toggles with TOG high. AHLB inverts.', 'touch (0, click), t_resp (60 ms)'],
  ['Microphone', '<code>mic</code> (MK)', 'electret: out, gnd. mems_analog: VDD, GND, OUT. mems_pdm: VDD, GND, CLK, DATA, LR', 'A test tone at spl dB SPL. The PDM mic outputs a real sigma-delta bit stream.', 'sens (-42 dBV/Pa), spl (94 dB), tone_f (1 kHz), i_d (0.5 mA), vbias (0.9 V), sens_dbfs (-26)'],
  ['IR receiver', '<code>irrx</code> (U)', 'OUT, GND, VS', 'With code set, outputs an NEC frame starting at 10 ms, active low.', 'code'],
  ['Antenna', '<code>antenna</code> (AE)', 'mono: feed. dipole: feed+, feed-. chip, pcb: feed, gnd', 'Radiation resistance with reactance at f0.', 'r_rad (50 Ω), x (0), f0 (2.45 GHz)'],
  ['RF attenuator', '<code>attenuator</code> (AT)', 'IN, OUT, GND', 'A matched pi network.', 'atten_db (10 dB), z0 (50 Ω)'],
  ['Balun', '<code>balun</code> (T)', 'UNBAL, GND, BAL+, BAL-', 'Coupled inductors, 1:1, 1:2 or 1:4.', 'lp (100 nH), k (0.98)'],
  ['SAW filter', '<code>saw</code> (FL)', 'IN, OUT, GND', 'A series resonance at f0 with the bandwidth and insertion loss.', 'f0 (433.92 MHz), bw (1 MHz), il_db (2.5 dB), z0 (50 Ω)'],
  ['RF amplifier', '<code>rfamp</code> (U)', 'IN, OUT, VCC, GND', 'Gain with compression at p1db and a pole at f3db, 50 Ω in and out.', 'gain_db (15), f3db (3 GHz), p1db (15 dBm), icc (30 mA)'],
  ['Peltier (TEC)', '<code>peltier</code> (TEC)', '+, -', 'Resistance plus a Seebeck voltage from the temperature difference it pumps.', 'r (2 Ω), seebeck (50 mV/K), rth (1 K/W)'],
  ['Gas sensor', '<code>gas</code> (U)', 'h1, h2, a, b', 'MQ-x: the sensing resistance falls with ppm and needs the heater warm.', 'r_h (33 Ω), ppm (100, live), r0, ppm0, k (the variant’s datasheet curve, below), tau_heat (30 s)'],
], 'blocks')}
<p>The gas sensor (<code>gas</code>) has three variants, and each starts with its own datasheet curve: the sensing resistance is Rs = r0 · (ppm / ppm0)<sup>-k</sup>. The fields <b>r0</b>, <b>ppm0</b> and <b>k</b> show <i>auto</i> with the variant's values until you type your own, and a value you typed wins.</p>
${tbl(['Variant', 'Gas', 'r0', 'ppm0', 'k'], [['<code>mq2</code>', 'LPG', '10 kΩ', '574 ppm', '0.45'], ['<code>mq135</code>', 'CO<sub>2</sub>', '76.6 kΩ', '117 ppm', '0.361'], ['<code>mq7</code>', 'CO', '10 kΩ', '99 ppm', '0.659']], 'fields')}
<p>The MQ-135 in 400 ppm of CO<sub>2</sub> reads about 49 kΩ. The sensor still needs its heater warm (<b>tau_heat</b> 30 s) before the resistance follows the gas.</p>
`;

// ------------------------------------------------------------------ controller and driver ICs (in the power chapter)
export const controllers = () => `
<h3>Controller and driver ICs</h3>
<p>These switch for real, edge by edge. Logic inputs and comparators are found to the exact instant. Outputs move with short edges behind their source and sink resistance. Output current comes from the part's own supply pins, so bootstrap capacitors discharge into the gate as on a board.</p>
<p><b>Duty and period readouts</b> (from 1.0.0). gatedrv, pwmctl, ledctl, hbridge and uc384x measure the duty cycle and period of each output as it switches: the schematic prints the duty over the output pin, and the Inspector's Live values read <b>Duty cycle GATE 43.5 %</b> and <b>Period GATE 10 µs</b>. They are signals too (<code>@U1[GATE_duty]</code>, <code>@U1[GATE_period]</code>). The readouts are <code>OUT</code> (gatedrv low and isolated, uc384x), <code>HO</code> (high_boot), <code>HO</code> and <code>LO</code> (half_bridge, and pwmctl or ledctl with sync), <code>GATE</code> (pwmctl, ledctl) and <code>OUT1</code>, <code>OUT2</code> (hbridge). They only read: nothing the engine solves depends on them.</p>
${facts('gatedrv', 'U', 'low: IN, VDD, GND, OUT. high_boot: IN, VDD, GND, HO, HS, VB. half_bridge: HIN, LIN, VDD, GND, HO, HS, LO, VB. isolated: IN, VDD1, GND1, OUT, GND2, VDD2, the two sides joined only by r_iso and c_iso (an old 4-pin isolated driver keeps one ground).', 'low, high_boot, half_bridge, isolated', 'approximate, verified ±6.3 %')}
${params([['VDD UVLO', 'vdd_uvlo, vdd_hys', 'V', '4.5, 0.3', '', D, 'Outputs held low below.'], ['VB-HS UVLO', 'vb_uvlo', 'V', '4.2', '> 0', D, ''], ['Peak source / sink current', 'src_a, snk_a', 'A', '2, 3', '> 0', D, 'Output resistance = 10 V / current.'], ['Propagation delay', 'tpd', 's', '20 ns (placed 50 ns)', '≥ 0', D, ''], ['Dead time', 'deadtime', 's', '0', '≥ 0', D, 'Half bridge.'], ['Input threshold, hysteresis', 'vth, vhys', 'V', '1.65, 0.8', '', D, ''], ['Interlock', 'interlock', '0 / 1', '0', '', D, 'Both outputs low if both inputs are high.'], ['Bootstrap diode', 'boot_diode', '0 / 1', '1', '', D, '']])}
${facts('hbridge', 'U', 'VM, GND, IN1, IN2, OUT1, OUT2', 'in1_in2 (DRV8871), pwm_dir', 'approximate')}
<p>Four switches with body diodes. in1_in2: 00 coast, 10 forward, 01 reverse, 11 brake. A high-side current above ilim recirculates for 25 µs.</p>
${params([['Switch on resistance', 'rds_on', 'Ω', '0.5 (placed 0.1)', '> 0', D, ''], ['Dead time', 'deadtime', 's', '200 ns', '≥ 0', D, ''], ['Current limit', 'ilim', 'A', '3.6', '> 0', D, ''], ['Input threshold', 'vth', 'V', '1.5', '> 0', D, ''], ['VM UVLO', 'vm_uvlo', 'V', '4.0', '> 0', D, '']])}
${facts('supervisor', 'U', 'VIN, GND, OUT', 'reset, uvlo, window', 'approximate')}
${params([['Threshold', 'vth', 'V', '2.93', '> 0', D, 'Falling.'], ['Hysteresis', 'hys', 'V', '1 % of vth', '≥ 0', D, ''], ['Reset delay', 'delay', 's', '200 µs (reset)', '≥ 0', D, ''], ['Window upper limit', 'vth_hi', 'V', '1.1 x vth', '> 0', D, ''], ['Output', 'rout, open_drain, active_high', '', '100 Ω, 0, 0', '', D, '']])}
${facts('pwmctl', 'U', 'VIN, GND, FB, COMP, CS, GATE, SS, EN, RT, and for the synchronous form SW, BOOT, HO, LO', 'vmode, cmode (UC3843), hyst, cot, pfc_tm (L6562), llc, qr', 'approximate, verified ±0.04 to ±7.9 %')}
<p>A switching controller. An error amplifier on FB drives COMP, and the reference starts softly. UVLO and an enable are built in. vmode compares COMP with a ramp. cmode turns off when CS reaches the COMP level (with slope compensation and leading-edge blanking). hyst and cot are hysteretic and constant on-time. pfc_tm is transition-mode PFC and qr is quasi-resonant valley switching. llc is a 50 % half bridge whose frequency falls as COMP rises.</p>
${params([['Reference', 'vref', 'V', '0.8 (pfc_tm 2.5)', '> 0', D, ''], ['Switching frequency', 'fsw', 'Hz', '200 kHz', '> 0', D, ''], ['Error amplifier', 'ea_gm, ea_gain', 'S, -', '1 mS, 10<sup>4</sup>', '> 0', D, ''], ['Duty limits', 'dmin, dmax', '', '0, 0.9', '0 to 1, dmin < dmax', D, ''], ['Slope compensation', 'slope', 'V/s', '0', '≥ 0', D, 'cmode.'], ['CS gain, limit', 'cs_gain, cs_limit', '-, V', '3, 1.0', '> 0', D, ''],
  ['Soft start', 'ss_time', 's', '1 ms', '≥ 0', D, ''], ['UVLO', 'uvlo_on, uvlo_off', 'V', '4.5, uvlo_on - 0.5', 'uvlo_off < uvlo_on', D, 'Set both when lowering uvlo_on below 4 V.'], ['Dead time', 'deadtime', 's', '50 ns', '≥ 0', D, ''], ['Gate drive', 'gate_drive', 'A', '1.0', '> 0', D, ''], ['On-time', 'ton', 's', '1 µs (pfc_tm 10 µs)', '> 0', D, ''], ['Blanking', 'blanking', 's', '100 ns', '≥ 0', D, ''],
  ['Ramp amplitude', 'vramp', 'V', '2.0', '> 0', D, 'vmode.'], ['Hysteresis window', 'vhys', 'V', '10 mV', '≥ 0', D, 'hyst.'], ['Frequency range', 'fmin, fmax', 'Hz', '0.5 x fsw, 2 x fsw', 'fmin < fmax', D, 'llc, qr, pfc.'], ['ZCD threshold', 'zcd_th', 'V', '50 mV', '> 0', D, ''], ['Gate clamp', 'vclamp', 'V', '15', '> 0', D, ''], ['Minimum off time', 'toff_min', 's', '200 ns', '≥ 0', D, ''], ['Restart', 't_restart', 's', '50 µs', '> 0', D, '']])}
${facts('ledctl', 'U', 'VIN, GND, CS, GATE, DIM', 'buck_cc, boost_cc', 'approximate')}
<p>Fixed-frequency peak-current LED driver: GATE on each cycle, off when CS reaches vcs. DIM enables it.</p>
${params([['CS threshold', 'vcs', 'V', '0.2', '> 0', D, ''], ['Switching frequency', 'fsw', 'Hz', '100 kHz (placed 200 kHz)', '> 0', D, ''], ['Blanking, gate drive, clamp, dmax, UVLO', 'blanking, gate_drive, vclamp, dmax, uvlo_on', '', '100 ns, 1 A, 15 V, 0.95, 4.5 V', '', D, '']])}
${facts('uc384x', 'U', 'COMP, FB, CS, RTCT, GND, OUT, VCC, VREF (the UC3842 / UC3843 DIP order)', 'none', 'approximate, checked against the vendor models in Simulate')}
<p>The live view's stand-in for a vendor UC384x current-mode controller (new in 0.8.0). It is not placed from the library: a vendor UC3843 part carries it as its live equivalent, and Simulate keeps running the vendor model. UVLO on VCC with a clamp, VREF behind its output resistance with a current limit and line regulation, a transconductance error amplifier into COMP, the RT/CT oscillator, the current comparator and the latch set by the oscillator pulse once the comparator releases it (reset wins). With COMP pulled below two diode drops the output stays low, the datasheet's shutdown. The four UC3843 examples set its numbers to the vendor model's.</p>
${params([['UVLO', 'uvlo_on, uvlo_off', 'V', '8.4, 7.6', 'uvlo_off < uvlo_on', D, ''], ['Supply current', 'iq_off, iq_on', 'A', '0.5 mA, 11 mA', '≥ 0', D, 'The start-up and operating currents of the TI datasheet.'], ['Reference', 'vref', 'V', '5', '> 0', D, 'Behind ref_rout, limited by ref_ilim. ref_lnr gives the line regulation around ref_vnom (12 V), 0 by default.'], ['Oscillator thresholds', 'osc_hi, osc_lo', 'V', '2.8, 1.1', 'osc_lo < osc_hi', D, 'RT/CT, discharged by idis (8.3 mA).'], ['Current sense', 'cs_off, cs_gain, cs_max', 'V, -, V', '1.4, 3, 1', '> 0', D, 'The trip level is min(max((V(COMP) - cs_off) / cs_gain, 0), cs_max).']])}
${facts('chgctl', 'U', 'VIN, BAT, GND, CS, GATE', 'cccv (Li-ion), float (lead-acid)', 'approximate')}
<p>A linear charger that drives an external PMOS or PNP: precharge, constant current set by the sense resistor between CS and BAT, constant voltage, termination.</p>
${params([['Charge current', 'ichg', 'A', '1', '> 0', D, ''], ['Float voltage', 'vfloat', 'V', '4.2 (float 13.6)', '> 0', D, ''], ['Termination current', 'iterm', 'A', '0.1 x ichg', '≥ 0', D, ''], ['Precharge current, threshold', 'precharge, vpre', 'A, V', '0.1 x ichg, 3.0', '', D, ''], ['Sense resistor', 'rsense', 'Ω', '0.1', '> 0', D, '']])}
`;
