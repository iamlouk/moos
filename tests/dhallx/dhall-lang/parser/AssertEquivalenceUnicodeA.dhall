-- RUN: %dhall --parse %lang/tests/parser/success/unit/AssertEquivalenceUnicodeA.dhall | FileCheck %s

-- CHECK: {{assert : x ≡ y}}
