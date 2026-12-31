\* Copyright (c) Michael Grier.
\* The remote ref and each host's view of it. Step 1 has fetch, one unpushed
\* claim, an accepted push, and a rejected push. A host owns an item only
\* when the remote claim names it.

---- MODULE Queue ----
EXTENDS Naturals

CONSTANTS Hosts, Items, NULL

VARIABLES tip, remoteClaim, fetched, pending, pendingItem, parent, believes

vars == <<tip, remoteClaim, fetched, pending, pendingItem, parent, believes>>

TypeOK ==
  /\ tip \in Nat
  /\ remoteClaim \in [Items -> Hosts \cup {NULL}]
  /\ fetched \in [Hosts -> Nat \cup {NULL}]
  /\ pending \in [Hosts -> BOOLEAN]
  /\ pendingItem \in [Hosts -> Items \cup {NULL}]
  /\ parent \in [Hosts -> Nat]
  /\ believes \in [Hosts -> [Items -> BOOLEAN]]
  /\ \A h \in Hosts : pending[h] => pendingItem[h] \in Items
  /\ \A h \in Hosts : fetched[h] # NULL => fetched[h] <= tip

\* A host owns an item only when the remote claim names that host.
\* A rejected push does not confer ownership.
Ownership ==
  \A h \in Hosts, i \in Items : believes[h][i] => remoteClaim[i] = h

Init ==
  /\ tip = 0
  /\ remoteClaim = [i \in Items |-> NULL]
  /\ fetched = [h \in Hosts |-> NULL]
  /\ pending = [h \in Hosts |-> FALSE]
  /\ pendingItem = [h \in Hosts |-> NULL]
  /\ parent = [h \in Hosts |-> 0]
  /\ believes = [h \in Hosts |-> [i \in Items |-> FALSE]]

\* Copies the current tip. Repeating it leaves the view unchanged, so a
\* finished run still has an enabled action.
Fetch(h) ==
  /\ fetched' = [fetched EXCEPT ![h] = tip]
  /\ UNCHANGED <<tip, remoteClaim, pending, pendingItem, parent, believes>>

\* One unpushed claim, based on the tip this host has fetched.
Prepare(h, i) ==
  /\ fetched[h] # NULL
  /\ ~pending[h]
  /\ pending' = [pending EXCEPT ![h] = TRUE]
  /\ pendingItem' = [pendingItem EXCEPT ![h] = i]
  /\ parent' = [parent EXCEPT ![h] = fetched[h]]
  /\ UNCHANGED <<tip, remoteClaim, fetched, believes>>

\* Accepted only when the parent is the current tip and the item is unclaimed.
\* The remote names this host, and only then does the host believe it owns it.
Accept(h) ==
  /\ pending[h]
  /\ parent[h] = tip
  /\ remoteClaim[pendingItem[h]] = NULL
  /\ tip' = tip + 1
  /\ remoteClaim' = [remoteClaim EXCEPT ![pendingItem[h]] = h]
  /\ believes' = [believes EXCEPT ![h] = [believes[h] EXCEPT ![pendingItem[h]] = TRUE]]
  /\ pending' = [pending EXCEPT ![h] = FALSE]
  /\ pendingItem' = [pendingItem EXCEPT ![h] = NULL]
  /\ UNCHANGED <<fetched, parent>>

\* The commit is discarded. Belief is unchanged, so a refusal does not
\* confer ownership.
Reject(h) ==
  /\ pending[h]
  /\ (parent[h] # tip \/ remoteClaim[pendingItem[h]] # NULL)
  /\ pending' = [pending EXCEPT ![h] = FALSE]
  /\ pendingItem' = [pendingItem EXCEPT ![h] = NULL]
  /\ UNCHANGED <<tip, remoteClaim, fetched, parent, believes>>

Next ==
  \/ \E h \in Hosts : Fetch(h) \/ Accept(h) \/ Reject(h)
  \/ \E h \in Hosts, i \in Items : Prepare(h, i)

Spec == Init /\ [][Next]_vars

====
