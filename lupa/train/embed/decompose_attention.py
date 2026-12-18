#!/usr/bin/env python3
import argparse
import math
from pathlib import Path

import numpy as np
import onnx
from onnx import helper, numpy_helper, shape_inference


def decompose(source: Path, target: Path) -> int:
    model = onnx.load(str(source))
    inferred = shape_inference.infer_shapes(model, strict_mode=False)
    shapes = {
        value.name: value
        for value in [
            *inferred.graph.input,
            *inferred.graph.value_info,
            *inferred.graph.output,
        ]
    }
    nodes = []
    initializers = []
    count = 0
    for node in model.graph.node:
        if node.op_type != 'Attention':
            nodes.append(node)
            continue
        attrs = {attr.name: helper.get_attribute_value(attr) for attr in node.attribute}
        if len(node.input) != 3 or len(node.output) != 1:
            raise ValueError(f'unsupported Attention {node.name}: inputs={list(node.input)}')
        if attrs.get('is_causal', 0) or attrs.get('softcap', 0.0) or attrs.get('qk_matmul_output_mode', 0):
            raise ValueError(f'unsupported Attention attributes {node.name}: {attrs}')
        scale = attrs.get('scale')
        if scale is None:
            dims = shapes[node.input[0]].type.tensor_type.shape.dim
            head_dim = dims[-1].dim_value
            if head_dim <= 0:
                raise ValueError(f'cannot infer head_dim for {node.name}')
            scale = 1.0 / math.sqrt(head_dim)
        prefix = f'lupa_attn_{count}'
        count += 1
        kt = f'{prefix}_kt'
        qk = f'{prefix}_qk'
        scaled = f'{prefix}_scaled'
        probs = f'{prefix}_probs'
        scale_name = f'{prefix}_scale'
        initializers.append(
            numpy_helper.from_array(np.array(scale, dtype=np.float32), scale_name)
        )
        nodes.extend([
            helper.make_node('Transpose', [node.input[1]], [kt], name=f'{prefix}_transpose', perm=[0, 1, 3, 2]),
            helper.make_node('MatMul', [node.input[0], kt], [qk], name=f'{prefix}_qk'),
            helper.make_node('Mul', [qk, scale_name], [scaled], name=f'{prefix}_scale'),
            helper.make_node('Softmax', [scaled], [probs], name=f'{prefix}_softmax', axis=-1),
            helper.make_node('MatMul', [probs, node.input[2]], [node.output[0]], name=f'{prefix}_out'),
        ])
    if count == 0:
        return 0
    model.graph.ClearField('node')
    model.graph.node.extend(nodes)
    model.graph.initializer.extend(initializers)
    onnx.checker.check_model(model)
    onnx.save(model, str(target))
    return count


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument('source', type=Path)
    parser.add_argument('target', type=Path)
    args = parser.parse_args()
    count = decompose(args.source, args.target)
    print(f'{args.source} -> {args.target}: {count} Attention nodes decomposed')


if __name__ == '__main__':
    main()
