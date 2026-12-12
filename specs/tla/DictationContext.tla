--------------------------- MODULE DictationContext ---------------------------
EXTENDS Naturals
\* A cancelled take may finish local recovery after the next dictation.
\* Its words never go to paste or ordinary history. Its window never
\* supplies spellings to a later take, even if the read finishes late.
CONSTANT Bug
VARIABLES id, active, reads, terms, cancelled, recovering, recovered, pasted, used
vars == <<id, active, reads, terms, cancelled, recovering, recovered, pasted, used>>
Init == /\ id = 0 /\ active = FALSE /\ reads = {} /\ terms = 0
        /\ cancelled = {} /\ recovering = {} /\ recovered = {}
        /\ pasted = {} /\ used = {}
Begin == /\ ~active /\ id < 3 /\ id' = id + 1 /\ active' = TRUE
         /\ reads' \in {reads, reads \cup {id+1}}
         /\ terms' = 0
         /\ UNCHANGED <<cancelled,recovering,recovered,pasted,used>>
Read(i) == /\ i \in reads /\ reads' = reads \ {i}
           /\ terms' = IF (active /\ i = id) \/ Bug = "stale" THEN i ELSE terms
           /\ UNCHANGED <<id,active,cancelled,recovering,recovered,pasted,used>>
Finish == /\ active /\ active' = FALSE /\ pasted' = pasted \cup {id}
          /\ used' = used \cup {<<id,terms>>}
          /\ UNCHANGED <<id,reads,terms,cancelled,recovering,recovered>>
Escape == /\ active /\ active' = FALSE /\ cancelled' = cancelled \cup {id}
          /\ recovering' \in {recovering, recovering \cup {id}}
          /\ UNCHANGED <<id,reads,terms,recovered,pasted,used>>
Recover(i) == /\ i \in recovering /\ recovering' = recovering \ {i}
              /\ recovered' = recovered \cup {i}
              /\ pasted' = IF Bug = "paste" THEN pasted \cup {i} ELSE pasted
              /\ UNCHANGED <<id,active,reads,terms,cancelled,used>>
Next == Begin \/ Finish \/ Escape \/ (\E i \in 1..3 : Read(i) \/ Recover(i))
        \/ (id = 3 /\ ~active /\ UNCHANGED vars)
Spec == Init /\ [][Next]_vars
NoCancelledPaste == cancelled \cap pasted = {}
OnlyOwnWindow == \A pair \in used : pair[2] \in {0,pair[1]}
OnlyCancelledRecovered == recovered \subseteq cancelled
=============================================================================
