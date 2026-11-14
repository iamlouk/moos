-- RUN: %dhall --parse %lang/tests/parser/success/unit/AssertEquivalenceUnicodeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{assert : x ≡ y}}
