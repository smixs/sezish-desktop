---------------------------- MODULE DictationFiles ----------------------------
EXTENDS Naturals, FiniteSets
\* Successful writes publish the index before pruning the old audio and
\* text. Failed takes have audio only. A retry keeps its original age and
\* is exempt from pruning for that write. The small cap exercises overflow.
CONSTANT Bug
VARIABLES latest, ready, pending, wav, txt
vars == <<latest, ready, pending, wav, txt>>
Cap == 2
Keep(s) == {i \in s : Cardinality({j \in s : j > i}) < Cap}
Init == /\ latest = 2 /\ ready = {1} /\ pending = {2}
        /\ wav = {1,2} /\ txt = {}
\* Launch from a legacy index with no text files.
VARIABLE opened
Start == Init /\ opened = FALSE
Open == /\ ~opened /\ opened' = TRUE
        /\ txt' = IF Bug = "skip" THEN {} ELSE ready
        /\ UNCHANGED <<latest,ready,pending,wav>>
Publish(r,p) == /\ ready' = r /\ pending' = p
                /\ wav' = r \cup p /\ txt' = r
Add == /\ latest < 5 /\ latest' = latest + 1
       /\ \/ Publish(Keep(ready \cup {latest'}),pending)
          \/ Publish(Keep(ready),pending \cup {latest'})
Retry == \E i \in pending :
           /\ Publish(Keep(ready) \cup {i},pending \ {i})
           /\ UNCHANGED latest
Remove == \E i \in (ready \cup pending) :
            /\ Publish(ready \ {i},pending \ {i})
            /\ UNCHANGED latest
FailedIndex == /\ UNCHANGED <<latest,ready,pending,txt>>
               /\ wav' = IF Bug = "early" THEN pending \cup (Keep(ready \cup {latest+1}) \ {latest+1}) ELSE wav
Next == Open \/ (opened /\ UNCHANGED opened /\ (Add \/ Retry \/ Remove \/ FailedIndex))
Spec == Start /\ [][Next]_<<vars,opened>>
AudioSafe == wav = (ready \cup pending)
TextMatches == opened => txt = ready
=============================================================================
