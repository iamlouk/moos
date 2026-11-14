-- RUN: %dhall --parse %lang/tests/parser/success/unit/AssertA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{assert : T ≡ T}}
