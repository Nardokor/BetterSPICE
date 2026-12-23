// J6 group E: the modules of the ports in this group (see index.ts).
import type { Mod } from './index';
import * as loadsw from './loadsw';
import * as hsctl from './hsctl';
import * as power2 from './power2';
import * as tcouple from './tcouple';
import * as mech from './mech';
import * as ctrlx from './ctrlx';
import * as bldc from './bldc';

export const MODS: Mod[] = [loadsw, hsctl, power2, tcouple, mech, ctrlx, bldc];
