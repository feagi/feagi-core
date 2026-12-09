# A Glossary of Common Terms used in FEAGI's Source Code and Applications

## C

**Cortical Area**
A grouping of one or more neurons organized in some layout in order to process information in some manner


**Cortical SubUnit**
A Cortical area under a COrtical unit

**Cortical Type**
Top level grouping between cortical area classifications. Asserts the high level nature, use-case, and Interactibility
of cortical areas. The Cortical SuperTypes are:
- Foundation: Unique Cortical areas that allow interaction with core level systems of FEAGI itself
- DataProcessingUnit: Cortical areas that are intended to take in input, process / store it, and output it
- InputProcessingUnit: Cortical areas that directly translate some form of data input from an embodiment into a voxel neuronal representation
- OutputProcessingUnit: Cortical Areas that translate voxel neuron representation into standard computational data to drive embodiements
- (TBD) Tunable: Cortical Areas that allow tuning of behavior within a Cortical Unit and its associated Input and Output cortical areas. For example, brightness control on an input vision cortical area.

**Cortical SubType**
A specific class of cortical area under a Cortical SuperType. The cortical areas you click in the Brain Visualizer
are of a cortical type. A cortical type narrows its usecase to something more specific. Each cortical type can also
support one or more neuron models, depending on its usecase.

**Cortical Unit**
A controlled collection of Input, Output, and Tuner cortical areas that represent some "interface" of an embodiment.
For example, a Servo Cortical Unit has an Output area that allows control of the motor's rotation, and an Input area that
is encoding its current point in rotation.


## N

**Neuron**\
The smallest unit of compute in FEAGI. Takes in a potential, and depending on internal mathematical modeling and internal state, will fire or not. 