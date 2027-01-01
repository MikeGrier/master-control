\* Copyright (c) Michael Grier.
\* The remote ref and each host's view of it. Step 1 has fetch, one unpushed
\* claim, an accepted push, and a rejected push. A host owns an item only
\* when the remote claim names it.
\*
\* Fetch copies the remote claim as well as the tip. Prepare refuses an item
\* that copied claim already names. Accept is only the fast-forward check:
\* the parent this host prepared is the current tip. It does not also consult
\* the live claim. A claim recorded without moving the tip is outside this
\* step, and git would accept that parent.

---- MODULE Queue ----
EXTENDS Naturals

CONSTANTS Hosts, Items, NULL

VARIABLES tip, remoteClaim, fetched, fetchedClaim, pending, pendingItem, parent, believes

vars == <<tip, remoteClaim, fetched, fetchedClaim, pending, pendingItem, parent, believes>>

TypeOK ==
  /\ tip \in Nat
  /\ remoteClaim \in [Items -> Hosts \cup {NULL}]
  /\ fetched \in [Hosts -> Nat \cup {NULL}]
  /\ fetchedClaim \in [Hosts -> [Items -> Hosts \cup {NULL}]]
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
  /\ fetchedClaim = [h \in Hosts |-> [i \in Items |-> NULL]]
  /\ pending = [h \in Hosts |-> FALSE]
  /\ pendingItem = [h \in Hosts |-> NULL]
  /\ parent = [h \in Hosts |-> 0]
  /\ believes = [h \in Hosts |-> [i \in Items |-> FALSE]]

\* Copies the current tip. Repeating it leaves the view unchanged, so a
\* finished run still has an enabled action.
Fetch(h) ==
  /\ fetched' = [fetched EXCEPT ![h] = tip]
  /\ fetchedClaim' = [fetchedClaim EXCEPT ![h] = remoteClaim]
  /\ UNCHANGED <<tip, remoteClaim, pending, pendingItem, parent, believes>>

\* One unpushed claim, based on the tip and claim map this host has fetched.
\* An item the fetched claim already names is not prepared.
Prepare(h, i) ==
  /\ fetched[h] # NULL
  /\ ~pending[h]
  /\ fetchedClaim[h][i] = NULL
  /\ pending' = [pending EXCEPT ![h] = TRUE]
  /\ pendingItem' = [pendingItem EXCEPT ![h] = i]
  /\ parent' = [parent EXCEPT ![h] = fetched[h]]
  /\ UNCHANGED <<tip, remoteClaim, fetched, fetchedClaim, believes>>

\* Accepted when the prepared parent is the current tip. That is the
\* fast-forward check. The remote names this host, and only then does the
\* host believe it owns the item.
Accept(h) ==
  /\ pending[h]
  /\ parent[h] = tip
  /\ tip' = tip + 1
  /\ remoteClaim' = [remoteClaim EXCEPT ![pendingItem[h]] = h]
  /\ believes' = [believes EXCEPT ![h] = [believes[h] EXCEPT ![pendingItem[h]] = TRUE]]
  /\ pending' = [pending EXCEPT ![h] = FALSE]
  /\ pendingItem' = [pendingItem EXCEPT ![h] = NULL]
  /\ UNCHANGED <<fetched, fetchedClaim, parent>>

\* The commit is discarded. Belief is unchanged, so a refusal does not
\* confer ownership. A stale parent is the refusal; an occupied item is
\* refused by not preparing it.
Reject(h) ==
  /\ pending[h]
  /\ parent[h] # tip
  /\ pending' = [pending EXCEPT ![h] = FALSE]
  /\ pendingItem' = [pendingItem EXCEPT ![h] = NULL]
  /\ UNCHANGED <<tip, remoteClaim, fetched, fetchedClaim, parent, believes>>

Next ==
  \/ \E h \in Hosts : Fetch(h) \/ Accept(h) \/ Reject(h)
  \/ \E h \in Hosts, i \in Items : Prepare(h, i)

Spec == Init /\ [][Next]_vars

====
