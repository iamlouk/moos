-- RUN: %dhall --parse %lang/tests/parser/success/unit/operators/PrecedenceRecordA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{a // b c ∧ d // e\.[{] x [}] ∧ f}}
