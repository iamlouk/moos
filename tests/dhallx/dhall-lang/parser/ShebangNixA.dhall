-- RUN: %dhall --parse %lang/tests/parser/success/unit/ShebangNixA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{42}}
