-- RUN: %dhall --parse %lang/tests/parser/success/unit/AssertEquivalenceA.dhall | FileCheck %s

-- CHECK: {{assert : x ≡ y}}
