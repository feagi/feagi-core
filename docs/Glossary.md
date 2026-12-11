# A Glossary of Common Terms used in FEAGI's Source Code and Applications

## A

**Agent**
A FEAGI Node that can send / receive sensor / motor data to allow a FEAGI instance to interact with the
world. 1 or more Agents make up a FEAGI Embodiment. An Agent reports what Cortical Subunits it represents,
depending on the FEAGI server configuration, the server will allocate any cortical areas needed to allow
the agent to read / write to those areas.

## B 
**Brain**
The FEAGI Brain is the main Node of the FEAGI Ecosystem. It handles the actual neuron simulation to power
the computation. It is literally the brains of the operation, and what allows every embodiment to react to
the world around it.

## C

**Cortical Area**
A grouping of one or more neurons organized in some layout in order to process information in some manner

**Cortical SubUnit**
A Cortical area under a Cortical unit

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

## E

**Embodiment**
A representation of some actor that FEAGI can control. This could be something like a physical robot, or a
virtualized one within a program such as Mujoco. This could also be something like a video game character.
Effectively, the total sum of things that a FEAGI genome uses to see and interact with the world is
called the embodiment.


## N

**Neuron**
The smallest unit of compute in FEAGI. Takes in a potential, and depending on internal mathematical modeling and internal state, will fire or not. 


**Node**
Some FEAGI Related Application / Device / Entity that exists that can interact with other FEAGI Nodes.
The FEAGI brain Server and individual agents are each nodes.
