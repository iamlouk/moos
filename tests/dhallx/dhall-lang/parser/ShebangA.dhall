-- RUN: %dhall --parse %lang/tests/parser/success/unit/ShebangA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"A"}}
