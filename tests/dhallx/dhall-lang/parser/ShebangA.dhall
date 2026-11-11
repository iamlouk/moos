-- RUN: %dhall --parse %lang/tests/parser/success/unit/ShebangA.dhall | FileCheck %s

-- CHECK: {{"A"}}
