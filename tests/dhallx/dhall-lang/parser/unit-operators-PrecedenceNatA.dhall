-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/PrecedenceNatA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{a \+ b \* d \+ e f \* \(g \+ h\)}}
