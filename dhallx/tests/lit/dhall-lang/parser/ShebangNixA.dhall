-- RUN: %dhall --parse %lang/tests/parser/success/unit/ShebangNixA.dhall | FileCheck %s

-- CHECK: {{42}}
