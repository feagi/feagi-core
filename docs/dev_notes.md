# Quick notes as we prep for migration


## Dont edit the proc macros (unless you see very explicit and obvious bugs)
There are some issues with the various macros and some need to be be redone and cleared. However, they impact many 
aspects of the program and some are done in a certain way due to future plans. Since this can cause radical code shifts
for the time being, do not edit them unless there is an obvious striaghtforward bug to correct.


## Do not parse JSON manually, make use of Serde and structs
manually parsing serde Values is a great way to end up with unmaintainable code. Use structs that can be serialized to
and from serde. I understand this may make things that have optional or diverse fields difficult to integrate. Make
use of enums in these fields were possible, or step back to reconsider the methodology.
I understand things like "serde(skip)" exist but overall thats more for skipping internal data like Phantom zero byte
size data or pointers that have no meaningful representation. If you must work with these things due to compatibility
reasons with existing tooling, keep such things isolated and use a bridge converter to work with them, such that it can
be dropped easily when we have time to update the tooling itself.

## "Basis" crates / modules are common shared code for the project / crate / system
The pattern usually is everything of the same nesting level as a basis crate / module will use it, with basis not
having any dependencies to its siblings (to prevent recursive dependencies). Odds are that any struct you need for
something is in a basis crate, please be cautious as to duplicate systems as it leads to confusion and code bloat

## Item privacy exists for a reason
This is still a bit WIP and needs cleaning, but the general concept is clear. A lot of things will not have their
internal members public for a reason. Opening them leads to unpredictable code and in the case of multithreading,
crashes. Be very cautious of exposing something private unless theres no better way to get information that you need.

## Similar note: Generally stay away from smart pointers (Arc, RWLock, etc)
These make it very easy to share resources across the program and even threads. Its not fair to say that they are 
"bad" as they absolutely have their purpose, and in many cases actually are the most performant and practical way to
handle some task. However, in the context of parallel processing it is bad as many of these cause locks which will
obliterate performance. Further more, these smart pointers are often not portable to other platforms (embedded, GPUs, etc),
which means you may initially go fast at developing using these, but the moment you try porting your code to such a
platform, you will discover that the architecture is fundamentally impossible to port over and thus wasting a ton of time.
Again, I dont want to say they are "bad" but you need to be very cautious of when and how they are used. They do
make things easy and LLMs will try to gravitate to them, but if used in the wrong place will become a complete 
show stopper.

## Feature gating needs some work, but be sensible
In this context, feature gating refers to having blocks of code be toggled on or off by a flag.
There are issues that still need resolving, so if an LLM suggest changes, it is likely correct. However,
be sensible in what you are trying to feature gate. There is no need to try to make genome loading alloc gated, for
example.

## no-std embedded pitfalls
There is a reason I am pushing for no alloc usage on embedded. while express-if does provide alloc-like
support (in fact, some dependencies may force you to even enable it), it has a lot of risks as mentioned here
https://docs.espressif.com/projects/rust/book/application-development/alloc.html
In general, I highly recommend reading through this whole book as its not long but it gives a lot of context.
It also discusses setting up a toolchain, which I absolutely recommend since an LLM will pick old and or outdated
libraries, which their tooling will walk through an intended feature set and configure things directly.
For code that may end up on embedded chips, avoid the use of alloc related systems, such as vectors or strings.
There is a system to allow usage of various data types in feagi-basis/collections/quant_indexed, effectively a
"linear collection" wrapper that can act as a bridge for various backends. You can also make use of heapless, a 
dependency crate we are using that gives various types similar to std equivalents for no-std (such as heapless
vectors and heapless strings.) Keep in mind that the catch with Heapless structs is you define a storage size that is
static for the compile of the program. Ergo, if you make a Heapless::Vec of 100 elements, it will allocate
100 elements of space from program load, even if it remains empty the whole time.
Heapless also has some trees which are similar to hashmaps in some manners, but not 
quite. Hashmaps / Hashsets outright cannot be used on embedded (see trees if you absolutely have no alternative, but
realistically think about your approach)

## Agent registration is untested, creating a side crate as a standin is acceptable
For these things, given the current state of the project it may not be usable (particuarly data streaming).
If you must get these things to work, feel free to make a sister crate and do work in there

## Dont publish any internal crates
Only publish the outer core crate. Thats all thats needed. Update the CI to ensure thats the case.

## Be very cautious of magic values, add only an interop for working with elgacy stuff

## When maintaining compatibility with legacy, uses bridges instead of changing implementations
Do not change how internal systems work just to have legacy compatibility, make use of bridging conversion functions
instead

## Theres still more work to be done on core for cleanup, particularly in regards to macros

## For now from the outside of core (NOT THE INSIDE), set the Feagi Index Quantization to Feagi legacy
You will see this very often as FIQ. As we dont have or even really need index quant swapping for now, the outer most
structs as called from feagi-rs (as well as saving genomes and the such) can enforce the use of FIQ. Similar goes
with the Neuron model being set to Feagi legacy with its only supported data quant being 32 bit (note that the power
area has a unique Neuron Model type that should be used instead.)








