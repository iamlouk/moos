-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/hashA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\./a\.dhall sha256:16173e984d35ee3ffd8b6b79167df89480e67d1cd03ea5d0fc93689e4d928e61}}
