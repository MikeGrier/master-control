\* Copyright (c) Michael Grier.
\* A finite counter. It is the command's own check, not a protocol.

---- MODULE Witness ----
EXTENDS Integers

VARIABLE x

Init == x = 0

\* Advances until the bound, then stutters. The last state stays enabled,
\* so a holding run is not a deadlock.
Next == x' = IF x < 2 THEN x + 1 ELSE x

\* Holds in every reachable state.
Bound == x <= 2

\* Fails once the counter reaches the bound.
StillBelow == x <= 1

Spec == Init /\ [][Next]_x

====
