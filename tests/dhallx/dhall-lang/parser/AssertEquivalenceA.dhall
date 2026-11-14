-- RUN: %dhall --parse %lang/tests/parser/success/unit/AssertEquivalenceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{assert : x ≡ y}}
