-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/PrecedenceEquivalenceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{2 \+ 3 \* 4 ≡ 4 \* 3 \+ 2}}
