// 3D models. `model_convert` reads a file into a SceneKit scene and runs in a process of its own (see model.rs), because
// Apple's importers can crash on damaged files. The rest shows such a scene, on the main thread except for `model_read`.
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
#import <AppKit/AppKit.h>
#import <ModelIO/ModelIO.h>
#import <SceneKit/ModelIO.h>
#import <SceneKit/SceneKit.h>
#include "meshopt.h"

typedef struct {
    const char *name;
    const uint8_t *bytes;
    size_t length;
} File;

typedef struct {
    float size[3];
    /// Faces that are triangles, and those with more corners.
    int triangles, polygons, vertices, materials, clips;
} ModelFacts;

/// More than this isn't read from one list in a file.
static const NSUInteger MOST = 100 << 20;

static NSError *trouble(NSString *what) {
    return [NSError errorWithDomain:@"AB+" code:1 userInfo:@{ NSLocalizedDescriptionKey : what }];
}

static id kind(id value, Class class) {
    return [value isKindOfClass:class] ? value : nil;
}

static NSDictionary *map(id value) { return kind(value, NSDictionary.class); }
static NSArray *list(id value) { return kind(value, NSArray.class); }
static NSNumber *number(id value) { return kind(value, NSNumber.class); }
static NSString *string(id value) { return kind(value, NSString.class); }

/// The thing that `index` stands for in the list `name` of a glTF file.
static NSDictionary *nth(NSDictionary *gltf, NSString *name, id index) {
    NSArray *all = list(gltf[name]);
    NSNumber *i = number(index);
    return i && i.longLongValue >= 0 && i.unsignedLongLongValue < all.count ? map(all[i.unsignedIntegerValue]) : nil;
}

static float at(NSArray *numbers, NSUInteger i, float otherwise) {
    float f = i < numbers.count ? number(numbers[i]).floatValue : otherwise;
    return isfinite(f) ? f : otherwise;
}

// glTF

@interface Gltf : NSObject
@end

@implementation Gltf {
@public
    NSDictionary *json;
    NSData *chunk;
    NSURL *folder;
    NSMutableDictionary<NSNumber *, NSData *> *buffers;
    NSMutableDictionary<NSNumber *, NSData *> *unpacked;
    NSMutableDictionary<NSNumber *, NSImage *> *images;
    NSMutableDictionary<NSNumber *, SCNMaterial *> *materials;
    NSMutableDictionary<NSNumber *, SCNNode *> *nodes;
}

/// What an address in the file leads to: data in the address itself, or a file in the same folder.
- (NSData *)load:(NSString *)uri {
    if (!uri) return nil;
    if ([uri hasPrefix:@"data:"]) {
        NSRange comma = [uri rangeOfString:@"," options:0 range:NSMakeRange(0, MIN(uri.length, 200u))];
        if (comma.location == NSNotFound) return nil;
        return [[NSData alloc] initWithBase64EncodedString:[uri substringFromIndex:comma.location + 1] options:NSDataBase64DecodingIgnoreUnknownCharacters];
    }
    NSString *path = uri.stringByRemovingPercentEncoding ?: uri;
    if ([path containsString:@":"] || [path hasPrefix:@"/"]) return nil;
    NSString *whole = [folder.path stringByAppendingPathComponent:path].stringByStandardizingPath;
    if (![whole hasPrefix:[folder.path.stringByStandardizingPath stringByAppendingString:@"/"]]) return nil;
    return [NSData dataWithContentsOfFile:whole options:NSDataReadingMappedIfSafe error:nil];
}

- (NSData *)view:(id)index {
    NSDictionary *view = nth(json, @"bufferViews", index), *packed = map(map(view[@"extensions"])[@"EXT_meshopt_compression"]);
    if (!packed) return [self slice:view];
    NSData *had = unpacked[index];
    if (had) return had;
    NSData *from = [self slice:packed];
    NSUInteger count = number(packed[@"count"]).unsignedIntegerValue, stride = number(packed[@"byteStride"]).unsignedIntegerValue;
    NSString *mode = string(packed[@"mode"]), *filter = string(packed[@"filter"]);
    if (!from.length || !count || !stride || stride > 256 || count > MOST * 4 / stride) return nil;
    NSMutableData *out = [NSMutableData dataWithLength:count * stride];
    if ([mode isEqual:@"ATTRIBUTES"]) {
        if (!meshopt_attributes(from.bytes, from.length, out.mutableBytes, count, stride)) return nil;
        if ([filter isEqual:@"OCTAHEDRAL"] && (stride == 4 || stride == 8)) meshopt_directions(out.mutableBytes, count, stride);
        if ([filter isEqual:@"QUATERNION"] && stride == 8) meshopt_turns(out.mutableBytes, count);
        if ([filter isEqual:@"EXPONENTIAL"]) meshopt_powers(out.mutableBytes, count * stride / 4);
    } else {
        NSMutableData *all = [NSMutableData dataWithLength:count * 4];
        BOOL triangles = [mode isEqual:@"TRIANGLES"];
        if (stride != 2 && stride != 4) return nil;
        if (!(triangles ? meshopt_triangles : meshopt_indices)(from.bytes, from.length, all.mutableBytes, count)) return nil;
        if (stride == 4) out = all;
        else for (NSUInteger i = 0; i < count; i++) ((uint16_t *)out.mutableBytes)[i] = (uint16_t)((uint32_t *)all.mutableBytes)[i];
    }
    if (!unpacked) unpacked = [NSMutableDictionary new];
    unpacked[index] = out;
    return out;
}

- (NSData *)slice:(NSDictionary *)view {
    NSNumber *which = number(view[@"buffer"]);
    if (!view || !which) return nil;
    NSData *whole = buffers[which];
    if (!whole) {
        NSDictionary *buffer = nth(json, @"buffers", which);
        whole = string(buffer[@"uri"]) ? [self load:buffer[@"uri"]] : (which.intValue == 0 ? chunk : nil);
        if (!whole) return nil;
        buffers[which] = whole;
    }
    NSUInteger from = number(view[@"byteOffset"]).unsignedIntegerValue, length = number(view[@"byteLength"]).unsignedIntegerValue;
    if (from > whole.length || length > whole.length - from) return nil;
    return [whole subdataWithRange:NSMakeRange(from, length)];
}

static NSUInteger parts_of(NSString *type) {
    return [@{ @"SCALAR" : @1, @"VEC2" : @2, @"VEC3" : @3, @"VEC4" : @4, @"MAT4" : @16 }[type ?: @""] unsignedIntegerValue];
}

/// The numbers of an accessor as floats, or as whole numbers with `whole`.
- (NSData *)numbers:(id)index each:(NSUInteger *)each whole:(BOOL)whole {
    NSDictionary *a = nth(json, @"accessors", index);
    NSUInteger count = number(a[@"count"]).unsignedIntegerValue, n = parts_of(string(a[@"type"]));
    int type = number(a[@"componentType"]).intValue;
    NSUInteger size = type == 5120 || type == 5121 ? 1 : type == 5122 || type == 5123 ? 2 : type == 5125 || type == 5126 ? 4 : 0;
    if (!a || !count || !n || !size || count > MOST / n) return nil;
    NSMutableData *out = [NSMutableData dataWithLength:count * n * 4];
    *each = n;
    if (!a[@"bufferView"]) return out;
    NSData *from = [self view:a[@"bufferView"]];
    NSUInteger stride = number(nth(json, @"bufferViews", a[@"bufferView"])[@"byteStride"]).unsignedIntegerValue ?: n * size;
    NSUInteger start = number(a[@"byteOffset"]).unsignedIntegerValue;
    if (!from || stride > 4096 || start > from.length || (count - 1) * stride + n * size > from.length - start) return nil;
    BOOL shrink = number(a[@"normalized"]).boolValue;
    float *f = out.mutableBytes;
    uint32_t *u = out.mutableBytes;
    for (NSUInteger i = 0; i < count; i++) {
        const uint8_t *p = (const uint8_t *)from.bytes + start + i * stride;
        for (NSUInteger c = 0; c < n; c++, p += size) {
            double v = 0, most = 1;
            switch (type) {
                case 5120: v = *(const int8_t *)p; most = 127; break;
                case 5121: v = *p; most = 255; break;
                case 5122: { int16_t s; memcpy(&s, p, 2); v = s; most = 32767; break; }
                case 5123: { uint16_t s; memcpy(&s, p, 2); v = s; most = 65535; break; }
                case 5125: { uint32_t s; memcpy(&s, p, 4); v = s; break; }
                case 5126: { float s; memcpy(&s, p, 4); v = isfinite(s) ? s : 0; break; }
            }
            if (whole) *u++ = v > 0 ? (uint32_t)v : 0;
            else *f++ = (float)(shrink && most > 1 ? MAX(-1, v / most) : v);
        }
    }
    return out;
}

- (BOOL)texture:(NSDictionary *)info into:(SCNMaterialProperty *)to {
    NSDictionary *texture = nth(json, @"textures", info[@"index"]);
    NSNumber *source = number(texture[@"source"]) ?: number(map(map(texture[@"extensions"])[@"EXT_texture_webp"])[@"source"]);
    if (!source) return NO;
    NSImage *image = images[source];
    if (!image) {
        NSDictionary *about = nth(json, @"images", source);
        NSData *data = about[@"bufferView"] ? [self view:about[@"bufferView"]] : [self load:string(about[@"uri"])];
        image = data ? [[NSImage alloc] initWithData:data] : nil;
        if (!image) return NO;
        images[source] = image;
    }
    to.contents = image;
    to.mappingChannel = number(info[@"texCoord"]).integerValue & 1;
    NSDictionary *sampler = nth(json, @"samplers", texture[@"sampler"]);
    SCNWrapMode (^wrap)(id) = ^(id mode) {
        int m = number(mode).intValue;
        return m == 33071 ? SCNWrapModeClamp : m == 33648 ? SCNWrapModeMirror : SCNWrapModeRepeat;
    };
    to.wrapS = wrap(sampler[@"wrapS"]);
    to.wrapT = wrap(sampler[@"wrapT"]);
    if (number(sampler[@"magFilter"]).intValue == 9728) to.magnificationFilter = SCNFilterModeNearest;
    to.mipFilter = SCNFilterModeLinear;
    to.maxAnisotropy = 8;
    NSDictionary *moved = map(map(info[@"extensions"])[@"KHR_texture_transform"]);
    if (moved) {
        NSArray *offset = list(moved[@"offset"]), *scale = list(moved[@"scale"]);
        SCNMatrix4 m = SCNMatrix4MakeScale(at(scale, 0, 1), at(scale, 1, 1), 1);
        m = SCNMatrix4Mult(m, SCNMatrix4MakeRotation(-number(moved[@"rotation"]).doubleValue, 0, 0, 1));
        to.contentsTransform = SCNMatrix4Mult(m, SCNMatrix4MakeTranslation(at(offset, 0, 0), at(offset, 1, 0), 0));
    }
    return YES;
}

static NSColor *linear(NSArray *c, float otherwise) {
    CGFloat parts[4] = { at(c, 0, otherwise), at(c, 1, otherwise), at(c, 2, otherwise), 1 };
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceLinearSRGB);
    CGColorRef colour = CGColorCreate(space, parts);
    NSColor *out = [[NSColor colorWithCGColor:colour] colorUsingColorSpace:NSColorSpace.sRGBColorSpace];
    CGColorRelease(colour);
    CGColorSpaceRelease(space);
    return out ?: NSColor.whiteColor;
}

static SCNMaterial *plain_material(void) {
    SCNMaterial *m = [SCNMaterial material];
    m.lightingModelName = SCNLightingModelPhysicallyBased;
    m.diffuse.contents = [NSColor colorWithSRGBRed:0.72 green:0.74 blue:0.78 alpha:1];
    m.roughness.contents = @0.55;
    m.metalness.contents = @0.0;
    m.doubleSided = YES;
    return m;
}

- (SCNMaterial *)material:(NSNumber *)index {
    NSDictionary *about = nth(json, @"materials", index);
    if (!about) {
        SCNMaterial *m = plain_material();
        m.diffuse.contents = NSColor.whiteColor;
        return m;
    }
    if (materials[index]) return materials[index];
    SCNMaterial *m = [SCNMaterial material];
    NSDictionary *pbr = map(about[@"pbrMetallicRoughness"]);
    NSDictionary *more = map(about[@"extensions"]);
    m.name = string(about[@"name"]);
    m.lightingModelName = more[@"KHR_materials_unlit"] ? SCNLightingModelConstant : SCNLightingModelPhysicallyBased;
    NSArray *base = list(pbr[@"baseColorFactor"]);
    if (![self texture:map(pbr[@"baseColorTexture"]) into:m.diffuse]) m.diffuse.contents = linear(base, 1);
    else m.multiply.contents = linear(base, 1);
    m.transparency = at(base, 3, 1);
    float metal = number(pbr[@"metallicFactor"]) ? number(pbr[@"metallicFactor"]).floatValue : 1;
    float rough = number(pbr[@"roughnessFactor"]) ? number(pbr[@"roughnessFactor"]).floatValue : 1;
    NSDictionary *both = map(pbr[@"metallicRoughnessTexture"]);
    if ([self texture:both into:m.metalness] && [self texture:both into:m.roughness]) {
        m.metalness.textureComponents = SCNColorMaskBlue;
        m.roughness.textureComponents = SCNColorMaskGreen;
        m.metalness.intensity = metal;
        m.roughness.intensity = rough;
    } else {
        m.metalness.contents = @(metal);
        m.roughness.contents = @(rough);
    }
    NSDictionary *normal = map(about[@"normalTexture"]);
    if ([self texture:normal into:m.normal] && number(normal[@"scale"])) m.normal.intensity = number(normal[@"scale"]).floatValue;
    if ([self texture:map(about[@"occlusionTexture"]) into:m.ambientOcclusion]) m.ambientOcclusion.textureComponents = SCNColorMaskRed;
    NSArray *glow = list(about[@"emissiveFactor"]);
    if (![self texture:map(about[@"emissiveTexture"]) into:m.emission]) m.emission.contents = linear(glow, 0);
    m.doubleSided = number(about[@"doubleSided"]).boolValue;
    NSString *alpha = string(about[@"alphaMode"]) ?: @"OPAQUE";
    if ([alpha isEqual:@"OPAQUE"]) {
        m.transparency = 1;
        m.blendMode = SCNBlendModeReplace;
    } else if ([alpha isEqual:@"MASK"]) {
        float cut = number(about[@"alphaCutoff"]) ? number(about[@"alphaCutoff"]).floatValue : 0.5f;
        m.shaderModifiers = @{ SCNShaderModifierEntryPointFragment : [NSString stringWithFormat:@"if (_surface.diffuse.a < %f) discard_fragment();", MAX(0, MIN(1, cut))] };
    } else {
        m.transparencyMode = SCNTransparencyModeDualLayer;
    }
    return materials[index] = m;
}

/// Normals for a mesh that has none: each corner gets the mean of the faces around it.
static NSData *normals(NSData *places, NSData *corners) {
    NSUInteger count = places.length / 12;
    NSMutableData *out = [NSMutableData dataWithLength:places.length];
    const float *p = places.bytes;
    const uint32_t *c = corners.bytes;
    float *n = out.mutableBytes;
    for (NSUInteger i = 0; i + 2 < corners.length / 4; i += 3) {
        const float *a = p + c[i] * 3, *b = p + c[i + 1] * 3, *d = p + c[i + 2] * 3;
        float u[3] = { b[0] - a[0], b[1] - a[1], b[2] - a[2] }, v[3] = { d[0] - a[0], d[1] - a[1], d[2] - a[2] };
        float cross[3] = { u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0] };
        for (int k = 0; k < 3; k++) for (int j = 0; j < 3; j++) n[c[i + (NSUInteger)k] * 3 + (NSUInteger)j] += cross[j];
    }
    for (NSUInteger i = 0; i < count; i++) {
        float l = sqrtf(n[i * 3] * n[i * 3] + n[i * 3 + 1] * n[i * 3 + 1] + n[i * 3 + 2] * n[i * 3 + 2]);
        for (int k = 0; k < 3; k++) n[i * 3 + (NSUInteger)k] = l > 0 ? n[i * 3 + (NSUInteger)k] / l : (k == 1);
    }
    return out;
}

static SCNGeometrySource *source(NSData *data, SCNGeometrySourceSemantic what, NSUInteger each) {
    return [SCNGeometrySource geometrySourceWithData:data semantic:what vectorCount:(NSInteger)(data.length / 4 / each) floatComponents:YES
                                 componentsPerVector:(NSInteger)each bytesPerComponent:4 dataOffset:0 dataStride:(NSInteger)each * 4];
}

- (SCNGeometry *)geometry:(NSDictionary *)part skin:(NSArray **)skin {
    NSDictionary *has = map(part[@"attributes"]);
    NSUInteger each = 0;
    NSData *places = [self numbers:has[@"POSITION"] each:&each whole:NO];
    if (!places || each != 3) return nil;
    NSUInteger count = places.length / 12;
    NSData *corners = nil;
    if (part[@"indices"]) {
        corners = [self numbers:part[@"indices"] each:&each whole:YES];
        if (!corners || each != 1) return nil;
        for (NSUInteger i = 0; i < corners.length / 4; i++) if (((const uint32_t *)corners.bytes)[i] >= count) return nil;
    } else {
        NSMutableData *all = [NSMutableData dataWithLength:count * 4];
        for (NSUInteger i = 0; i < count; i++) ((uint32_t *)all.mutableBytes)[i] = (uint32_t)i;
        corners = all;
    }
    int mode = part[@"mode"] ? number(part[@"mode"]).intValue : 4;
    NSUInteger total = corners.length / 4;
    const uint32_t *c = corners.bytes;
    SCNGeometryPrimitiveType type = SCNGeometryPrimitiveTypeTriangles;
    NSMutableData *flat = nil;
    void (^add)(uint32_t) = ^(uint32_t i) { [flat appendBytes:&i length:4]; };
    if (mode == 5 || mode == 6) {
        flat = [NSMutableData new];
        for (NSUInteger i = 2; i < total; i++) {
            add(mode == 6 ? c[0] : c[i - 2 + (i & 1)]);
            add(mode == 6 ? c[i - 1] : c[i - 1 - (i & 1)]);
            add(c[i]);
        }
    } else if (mode >= 1 && mode <= 3) {
        type = SCNGeometryPrimitiveTypeLine;
        flat = [NSMutableData new];
        for (NSUInteger i = 0; i + 1 < total; i += mode == 1 ? 2 : 1) { add(c[i]); add(c[i + 1]); }
        if (mode == 2 && total > 2) { add(c[total - 1]); add(c[0]); }
    } else if (mode == 0) {
        type = SCNGeometryPrimitiveTypePoint;
    }
    if (flat) corners = flat;
    NSUInteger per = type == SCNGeometryPrimitiveTypeTriangles ? 3 : type == SCNGeometryPrimitiveTypeLine ? 2 : 1, pieces = corners.length / 4 / per;
    if (!pieces) return nil;
    corners = [corners subdataWithRange:NSMakeRange(0, pieces * per * 4)];

    NSMutableArray *sources = [NSMutableArray arrayWithObject:source(places, SCNGeometrySourceSemanticVertex, 3)];
    BOOL solid = [string(nth(json, @"materials", part[@"material"])[@"alphaMode"]) ?: @"OPAQUE" isEqual:@"OPAQUE"];
    void (^with)(NSString *, SCNGeometrySourceSemantic, NSUInteger) = ^(NSString *name, SCNGeometrySourceSemantic what, NSUInteger wants) {
        NSUInteger n = 0;
        NSData *data = has[name] ? [self numbers:has[name] each:&n whole:NO] : nil;
        if (n == 4 && what == SCNGeometrySourceSemanticColor && solid) {
            // The fourth number of a colour means nothing here, but SceneKit takes the others by it.
            NSMutableData *all = [data mutableCopy];
            for (NSUInteger i = 3; i < all.length / 4; i += 4) ((float *)all.mutableBytes)[i] = 1;
            data = all;
        }
        if (data && data.length / 4 / n == count && (n == wants || (what == SCNGeometrySourceSemanticColor && n == 4))) [sources addObject:source(data, what, n)];
    };
    with(@"NORMAL", SCNGeometrySourceSemanticNormal, 3);
    if (sources.count == 1 && per == 3) [sources addObject:source(normals(places, corners), SCNGeometrySourceSemanticNormal, 3)];
    with(@"TEXCOORD_0", SCNGeometrySourceSemanticTexcoord, 2);
    with(@"TEXCOORD_1", SCNGeometrySourceSemanticTexcoord, 2);
    with(@"TANGENT", SCNGeometrySourceSemanticTangent, 4);
    with(@"COLOR_0", SCNGeometrySourceSemanticColor, 3);
    SCNGeometryElement *element = [SCNGeometryElement geometryElementWithData:corners primitiveType:type primitiveCount:(NSInteger)pieces bytesPerIndex:4];
    if (type == SCNGeometryPrimitiveTypePoint) {
        element.pointSize = 3;
        element.minimumPointScreenSpaceRadius = 1.5;
        element.maximumPointScreenSpaceRadius = 6;
    }
    SCNGeometry *g = [SCNGeometry geometryWithSources:sources elements:@[ element ]];
    g.materials = @[ [self material:number(part[@"material"])] ];

    NSUInteger n = 0;
    NSData *weights = has[@"WEIGHTS_0"] ? [self numbers:has[@"WEIGHTS_0"] each:&n whole:NO] : nil;
    NSData *joints = n == 4 ? [self numbers:has[@"JOINTS_0"] each:&n whole:YES] : nil;
    if (joints && n == 4 && weights.length == count * 16 && joints.length == count * 16) *skin = @[ weights, joints ];
    return g;
}

- (SCNNode *)node:(NSNumber *)index deep:(int)deep {
    NSDictionary *about = nth(json, @"nodes", index);
    // A node with two parents, or its own, would never end.
    if (!about || nodes[index] || deep > 200) return nil;
    SCNNode *node = [SCNNode node];
    nodes[index] = node;
    node.name = string(about[@"name"]);
    NSArray *m = list(about[@"matrix"]);
    if (m.count == 16) {
        SCNMatrix4 to;
        CGFloat *parts = (CGFloat *)&to;
        for (NSUInteger i = 0; i < 16; i++) parts[i] = at(m, i, i % 5 == 0);
        node.transform = to;
    } else {
        NSArray *t = list(about[@"translation"]), *r = list(about[@"rotation"]), *s = list(about[@"scale"]);
        node.position = SCNVector3Make(at(t, 0, 0), at(t, 1, 0), at(t, 2, 0));
        node.orientation = SCNVector4Make(at(r, 0, 0), at(r, 1, 0), at(r, 2, 0), at(r, 3, 1));
        node.scale = SCNVector3Make(at(s, 0, 1), at(s, 1, 1), at(s, 2, 1));
    }
    for (id child in list(about[@"children"])) {
        SCNNode *c = number(child) ? [self node:child deep:deep + 1] : nil;
        if (c) [node addChildNode:c];
    }
    return node;
}

/// Meshes come after all nodes, because a skin names nodes anywhere in the file.
- (void)dress {
    for (NSNumber *index in nodes.allKeys) {
        NSDictionary *about = nth(json, @"nodes", index), *mesh = nth(json, @"meshes", about[@"mesh"]);
        for (id part in list(mesh[@"primitives"])) {
            NSArray *weights = nil;
            SCNGeometry *g = map(part) ? [self geometry:part skin:&weights] : nil;
            if (!g) continue;
            SCNNode *node = [SCNNode nodeWithGeometry:g];
            node.name = string(mesh[@"name"]);
            [nodes[index] addChildNode:node];
            NSDictionary *skin = nth(json, @"skins", about[@"skin"]);
            if (skin && weights) [self skin:skin on:node weights:weights];
        }
    }
}

- (void)skin:(NSDictionary *)skin on:(SCNNode *)node weights:(NSArray *)data {
    NSMutableArray *bones = [NSMutableArray new], *inverse = [NSMutableArray new];
    NSUInteger n = 0;
    NSData *binds = skin[@"inverseBindMatrices"] ? [self numbers:skin[@"inverseBindMatrices"] each:&n whole:NO] : nil;
    for (id joint in list(skin[@"joints"])) {
        SCNNode *bone = number(joint) ? nodes[joint] : nil;
        if (!bone) return;
        SCNMatrix4 m = SCNMatrix4Identity;
        if (n == 16 && binds.length / 64 > bones.count) for (NSUInteger i = 0; i < 16; i++) ((CGFloat *)&m)[i] = ((const float *)binds.bytes)[bones.count * 16 + i];
        [bones addObject:bone];
        [inverse addObject:[NSValue valueWithSCNMatrix4:m]];
    }
    const uint32_t *wide = [data[1] bytes];
    NSUInteger count = [data[1] length] / 4;
    NSMutableData *narrow = [NSMutableData dataWithLength:count * 2];
    for (NSUInteger i = 0; i < count; i++) {
        if (wide[i] >= bones.count) return;
        ((uint16_t *)narrow.mutableBytes)[i] = (uint16_t)wide[i];
    }
    if (!bones.count || bones.count > 0xffff) return;
    SCNGeometrySource *joints = [SCNGeometrySource geometrySourceWithData:narrow semantic:SCNGeometrySourceSemanticBoneIndices vectorCount:(NSInteger)count / 4
                                                          floatComponents:NO componentsPerVector:4 bytesPerComponent:2 dataOffset:0 dataStride:8];
    node.skinner = [SCNSkinner skinnerWithBaseGeometry:node.geometry bones:bones boneInverseBindTransforms:inverse
                                           boneWeights:source(data[0], SCNGeometrySourceSemanticBoneWeights, 4) boneIndices:joints];
}

- (void)animate {
    int clip = 0;
    for (id one in list(json[@"animations"])) {
        NSDictionary *about = map(one);
        NSMutableArray *tracks = [NSMutableArray new];
        double longest = 0;
        for (id c in list(about[@"channels"])) {
            NSDictionary *target = map(map(c)[@"target"]), *sampler = nil;
            NSArray *samplers = list(about[@"samplers"]);
            NSNumber *which = number(map(c)[@"sampler"]);
            if (which && which.unsignedIntegerValue < samplers.count) sampler = map(samplers[which.unsignedIntegerValue]);
            SCNNode *node = number(target[@"node"]) ? nodes[target[@"node"]] : nil;
            NSString *path = @{ @"translation" : @"position", @"rotation" : @"orientation", @"scale" : @"scale" }[string(target[@"path"]) ?: @""];
            NSUInteger n = 0, e = 0;
            NSData *times = [self numbers:sampler[@"input"] each:&e whole:NO], *values = [self numbers:sampler[@"output"] each:&n whole:NO];
            NSUInteger count = times.length / 4;
            BOOL curved = [string(sampler[@"interpolation"]) isEqual:@"CUBICSPLINE"], steps = [string(sampler[@"interpolation"]) isEqual:@"STEP"];
            NSUInteger wants = [path isEqual:@"orientation"] ? 4 : 3;
            if (!node || !path || e != 1 || n != wants || values.length / 4 < count * n * (curved ? 3 : 1)) continue;
            const float *t = times.bytes, *v = values.bytes;
            NSMutableArray *keys = [NSMutableArray new], *all = [NSMutableArray new];
            for (NSUInteger i = 0; i < count; i++) {
                const float *p = v + (curved ? i * 3 + 1 : i) * n;
                [keys addObject:@(MAX(0, t[i]))];
                [all addObject:n == 4 ? [NSValue valueWithSCNVector4:SCNVector4Make(p[0], p[1], p[2], p[3])] : [NSValue valueWithSCNVector3:SCNVector3Make(p[0], p[1], p[2])]];
            }
            longest = MAX(longest, [keys.lastObject doubleValue]);
            [tracks addObject:@[ node, path, keys, all, @(steps) ]];
        }
        if (longest <= 0) continue;
        NSString *name = string(about[@"name"]) ?: @"";
        for (NSArray *track in tracks) {
            NSMutableArray *keys = [NSMutableArray new], *all = [track[3] mutableCopy];
            for (NSNumber *t in track[2]) [keys addObject:@(MIN(1, t.doubleValue / longest))];
            // The first and last pose hold until the others are done too.
            if ([keys.firstObject doubleValue] > 0) { [keys insertObject:@0 atIndex:0]; [all insertObject:all.firstObject atIndex:0]; }
            if ([keys.lastObject doubleValue] < 1) { [keys addObject:@1]; [all addObject:all.lastObject]; }
            CAKeyframeAnimation *a = [CAKeyframeAnimation animationWithKeyPath:track[1]];
            // Steps have a time for the end of each value too.
            if ([track[4] boolValue]) { a.calculationMode = kCAAnimationDiscrete; [all removeLastObject]; if (!all.count) continue; }
            a.keyTimes = keys;
            a.values = all;
            a.duration = longest;
            a.repeatCount = INFINITY;
            [track[0] addAnimation:a forKey:[NSString stringWithFormat:@"%03d %@ %@", clip, track[1], name]];
        }
        clip++;
    }
}
@end

static SCNScene *read_gltf(NSURL *file, NSError **why) {
    NSData *data = [NSData dataWithContentsOfURL:file options:NSDataReadingMappedIfSafe error:why];
    if (!data) return nil;
    Gltf *g = [Gltf new];
    g->folder = file.URLByDeletingLastPathComponent;
    g->buffers = [NSMutableDictionary new];
    g->images = [NSMutableDictionary new];
    g->materials = [NSMutableDictionary new];
    g->nodes = [NSMutableDictionary new];
    NSData *json = data;
    uint32_t head[3];
    if (data.length > 20 && !memcmp(data.bytes, "glTF", 4)) {
        json = nil;
        memcpy(head, data.bytes, 12);
        if (head[1] != 2) { *why = trouble(@"it is glTF 1, and only version 2 can be shown"); return nil; }
        for (NSUInteger i = 12; i + 8 <= data.length;) {
            uint32_t part[2];
            memcpy(part, (const char *)data.bytes + i, 8);
            i += 8;
            if (part[0] > data.length - i) break;
            NSData *body = [data subdataWithRange:NSMakeRange(i, part[0])];
            if (part[1] == 0x4e4f534a && !json) json = body;
            if (part[1] == 0x004e4942 && !g->chunk) g->chunk = body;
            i += part[0];
        }
    }
    g->json = json ? map([NSJSONSerialization JSONObjectWithData:json options:0 error:nil]) : nil;
    if (!g->json) { *why = trouble(@"it is damaged"); return nil; }
    for (id need in list(g->json[@"extensionsRequired"])) {
        if ([need isEqual:@"KHR_draco_mesh_compression"]) {
            *why = trouble([NSString stringWithFormat:@"its shapes are packed in a way that AB+ can't read (%@)", need]);
            return nil;
        }
    }
    if (!list(g->json[@"nodes"]).count) {
        // Shapes that are meant for another program to place.
        NSMutableArray *all = [NSMutableArray new];
        for (NSUInteger i = 0; i < list(g->json[@"meshes"]).count; i++) [all addObject:@{ @"mesh" : @(i) }];
        NSMutableDictionary *more = [g->json mutableCopy];
        more[@"nodes"] = all;
        g->json = more;
    }
    SCNScene *scene = [SCNScene scene];
    NSArray *roots = list((nth(g->json, @"scenes", g->json[@"scene"] ?: @0))[@"nodes"]);
    if (!roots.count) {
        // Without a scene, everything that no other node holds.
        NSMutableIndexSet *held = [NSMutableIndexSet new];
        for (id n in list(g->json[@"nodes"])) for (id c in list(map(n)[@"children"])) if (number(c) && [c longLongValue] >= 0 && [c longLongValue] < 1 << 30) [held addIndex:[c unsignedIntegerValue]];
        NSMutableArray *all = [NSMutableArray new];
        for (NSUInteger i = 0; i < list(g->json[@"nodes"]).count; i++) if (![held containsIndex:i]) [all addObject:@(i)];
        roots = all;
    }
    for (id root in roots) {
        SCNNode *node = number(root) ? [g node:root deep:0] : nil;
        if (node) [scene.rootNode addChildNode:node];
    }
    [g dress];
    [g animate];
    return scene;
}

/// Triangles as they are in memory, each with corners of its own, so that edges stay sharp.
static SCNGeometry *loose(NSData *places) {
    NSUInteger count = places.length / 12;
    NSMutableData *order = [NSMutableData dataWithLength:count * 4];
    for (NSUInteger i = 0; i < count; i++) ((uint32_t *)order.mutableBytes)[i] = (uint32_t)i;
    SCNGeometryElement *e = [SCNGeometryElement geometryElementWithData:order primitiveType:SCNGeometryPrimitiveTypeTriangles primitiveCount:(NSInteger)count / 3 bytesPerIndex:4];
    NSArray *sources = @[ source(places, SCNGeometrySourceSemanticVertex, 3), source(normals(places, order), SCNGeometrySourceSemanticNormal, 3) ];
    SCNGeometry *g = [SCNGeometry geometryWithSources:sources elements:@[ e ]];
    g.materials = @[ plain_material() ];
    return g;
}

// 3MF

@interface Threemf : NSObject <NSXMLParserDelegate>
@end

@implementation Threemf {
@public
    /// By the name of its file and its number: the shapes and what they are made of.
    NSMutableDictionary<NSString *, SCNGeometry *> *shapes;
    NSMutableDictionary<NSString *, NSMutableArray *> *made;
    NSMutableDictionary<NSString *, NSArray *> *colours;
    NSMutableArray *build;
    NSString *file, *object, *unit, *group;
    NSMutableData *places, *corners;
    NSMutableArray *bases;
    NSColor *colour;
}

static SCNMatrix4 turned(NSString *text) {
    SCNMatrix4 m = SCNMatrix4Identity;
    NSArray *n = [text componentsSeparatedByCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
    n = [n filteredArrayUsingPredicate:[NSPredicate predicateWithFormat:@"length > 0"]];
    if (n.count != 12) return m;
    CGFloat *p = (CGFloat *)&m;
    for (NSUInteger i = 0; i < 12; i++) p[i / 3 * 4 + i % 3] = isfinite([n[i] doubleValue]) ? [n[i] doubleValue] : 0;
    return m;
}

static NSColor *hex(NSString *text) {
    unsigned v = 0;
    if (text.length < 7 || ![[NSScanner scannerWithString:[text substringWithRange:NSMakeRange(1, 6)]] scanHexInt:&v]) return nil;
    return [NSColor colorWithSRGBRed:(v >> 16) / 255.0 green:(v >> 8 & 255) / 255.0 blue:(v & 255) / 255.0 alpha:1];
}

static NSString *bare(NSString *name) {
    return [name hasPrefix:@"/"] ? [name substringFromIndex:1] : name;
}

- (NSString *)key:(NSString *)number in:(NSString *)path {
    return [NSString stringWithFormat:@"%@#%@", path ? bare(path) : file, number];
}

- (void)parser:(NSXMLParser *)parser didStartElement:(NSString *)name namespaceURI:(NSString *)space qualifiedName:(NSString *)whole attributes:(NSDictionary<NSString *, NSString *> *)a {
    name = [name componentsSeparatedByString:@":"].lastObject;
    NSString *path = a[@"p:path"];
    if ([name isEqual:@"vertex"]) {
        float v[3] = { a[@"x"].floatValue, a[@"y"].floatValue, a[@"z"].floatValue };
        [places appendBytes:v length:12];
    } else if ([name isEqual:@"triangle"]) {
        uint32_t v[3] = { (uint32_t)a[@"v1"].longLongValue, (uint32_t)a[@"v2"].longLongValue, (uint32_t)a[@"v3"].longLongValue };
        NSUInteger count = places.length / 12;
        if (v[0] < count && v[1] < count && v[2] < count) [corners appendBytes:v length:12];
    } else if ([name isEqual:@"model"]) {
        unit = unit ?: a[@"unit"];
    } else if ([name isEqual:@"object"]) {
        object = [self key:a[@"id"] in:nil];
        NSArray *from = a[@"pid"] ? colours[[self key:a[@"pid"] in:nil]] : nil;
        NSUInteger i = (NSUInteger)MAX(0, a[@"pindex"].integerValue);
        colour = i < from.count ? from[i] : nil;
    } else if ([name isEqual:@"mesh"]) {
        places = [NSMutableData new];
        corners = [NSMutableData new];
    } else if ([name isEqual:@"component"] && object) {
        if (!made[object]) made[object] = [NSMutableArray new];
        [made[object] addObject:@[ [self key:a[@"objectid"] in:path], [NSValue valueWithSCNMatrix4:turned(a[@"transform"])] ]];
    } else if ([name isEqual:@"item"]) {
        [build addObject:@[ [self key:a[@"objectid"] in:path], [NSValue valueWithSCNMatrix4:turned(a[@"transform"])] ]];
    } else if ([name isEqual:@"basematerials"] || [name isEqual:@"colorgroup"]) {
        bases = [NSMutableArray new];
        group = [self key:a[@"id"] in:nil];
    } else if ([name isEqual:@"base"] || [name isEqual:@"color"]) {
        [bases addObject:hex(a[@"displaycolor"] ?: a[@"color"]) ?: NSColor.lightGrayColor];
    }
}

- (void)parser:(NSXMLParser *)parser didEndElement:(NSString *)name namespaceURI:(NSString *)space qualifiedName:(NSString *)whole {
    name = [name componentsSeparatedByString:@":"].lastObject;
    if (([name isEqual:@"basematerials"] || [name isEqual:@"colorgroup"]) && group) colours[group] = bases;
    if (![name isEqual:@"mesh"] || !object || !corners.length) return;
    NSUInteger count = corners.length / 4;
    NSMutableData *p = [NSMutableData dataWithLength:count * 12];
    for (NSUInteger i = 0; i < count; i++) memcpy((char *)p.mutableBytes + i * 12, (const char *)places.bytes + ((const uint32_t *)corners.bytes)[i] * 12, 12);
    SCNGeometry *g = loose(p);
    if (colour) g.firstMaterial.diffuse.contents = colour;
    shapes[object] = g;
    places = corners = nil;
}

- (SCNNode *)node:(NSString *)key deep:(int)deep left:(int *)left {
    // A thing can be made of itself, or of so many copies that nothing could draw them.
    if (deep > 16 || --*left < 0) return nil;
    SCNNode *node = [SCNNode nodeWithGeometry:shapes[key]];
    for (NSArray *part in made[key]) {
        SCNNode *child = [self node:part[0] deep:deep + 1 left:left];
        child.transform = [part[1] SCNMatrix4Value];
        if (child) [node addChildNode:child];
    }
    return node;
}
@end

static SCNScene *read_3mf(const File *files, size_t count, NSString **unit) {
    Threemf *t = [Threemf new];
    t->shapes = [NSMutableDictionary new];
    t->made = [NSMutableDictionary new];
    t->colours = [NSMutableDictionary new];
    t->build = [NSMutableArray new];
    for (size_t i = 0; i < count; i++) {
        t->file = bare(@(files[i].name) ?: @"");
        NSXMLParser *parser = [[NSXMLParser alloc] initWithData:[NSData dataWithBytesNoCopy:(void *)files[i].bytes length:files[i].length freeWhenDone:NO]];
        parser.delegate = t;
        [parser parse];
    }
    *unit = @{ @"micron" : @"µm", @"centimeter" : @"cm", @"inch" : @"in", @"foot" : @"ft", @"meter" : @"m" }[t->unit ?: @""] ?: @"mm";
    SCNScene *scene = [SCNScene scene];
    int left = 100000;
    for (NSArray *item in t->build) {
        SCNNode *node = [t node:item[0] deep:0 left:&left];
        node.transform = [item[1] SCNMatrix4Value];
        if (node) [scene.rootNode addChildNode:node];
    }
    return scene;
}

// STL. Many files leave the directions of their faces empty, and Apple's importer believes them.

static SCNScene *read_stl(NSURL *file, NSError **why) {
    NSMutableData *text = [NSMutableData dataWithContentsOfURL:file options:0 error:why];
    if (!text) return nil;
    NSMutableData *places = [NSMutableData new];
    uint32_t count = 0;
    if (text.length >= 84) memcpy(&count, (const char *)text.bytes + 80, 4);
    BOOL binary = text.length >= 84 && 84 + (uint64_t)count * 50 <= text.length;
    // A text can't be this full of zeros, whatever its first word is.
    if (!binary && text.length > 134) binary = memchr(text.bytes, 0, MIN(text.length, 400u)) != NULL;
    if (binary) {
        count = (uint32_t)MIN(count, (text.length - 84) / 50);
        places.length = (NSUInteger)count * 36;
        for (uint32_t i = 0; i < count; i++) memcpy((char *)places.mutableBytes + (size_t)i * 36, (const char *)text.bytes + 84 + (size_t)i * 50 + 12, 36);
    } else {
        [text appendBytes:"" length:1];
        for (const char *p = text.bytes; (p = strstr(p, "vertex"));) {
            p += 6;
            float v[3];
            for (int k = 0; k < 3; k++) {
                char *end;
                v[k] = strtof(p, &end);
                p = end;
            }
            [places appendBytes:v length:12];
        }
        places.length -= places.length % 36;
    }
    float *f = places.mutableBytes;
    for (NSUInteger i = 0; i < places.length / 4; i++) if (!isfinite(f[i])) f[i] = 0;
    SCNScene *scene = [SCNScene scene];
    if (places.length) [scene.rootNode addChildNode:[SCNNode nodeWithGeometry:loose(places)]];
    return scene;
}

/// Everything else, through Apple's own importers.
static SCNScene *read_apple(NSURL *file, NSString *ext, NSError **why) {
    if ([@[ @"dae", @"scn" ] containsObject:ext]) return [SCNScene sceneWithURL:file options:@{ SCNSceneSourceConvertToYUpKey : @YES } error:why];
    MDLAsset *asset = [[MDLAsset alloc] initWithURL:file vertexDescriptor:nil bufferAllocator:nil preserveTopology:NO error:why];
    if (!asset || *why) return nil;
    [asset loadTextures];
    BOOL usd = [ext hasPrefix:@"usd"];
    for (MDLMesh *mesh in [asset childObjectsOfClass:MDLMesh.class]) {
        if (![mesh.vertexDescriptor attributeNamed:MDLVertexAttributeNormal]) [mesh addNormalsWithAttributeNamed:MDLVertexAttributeNormal creaseThreshold:0.6f];
    }
    SCNScene *scene = usd ? [SCNScene sceneWithURL:file options:nil error:nil] : nil;
    return scene ?: [SCNScene sceneWithMDLAsset:asset];
}

static void every(SCNNode *node, void (^what)(SCNNode *)) {
    what(node);
    [node enumerateChildNodesUsingBlock:^(SCNNode *n, BOOL *stop) { what(n); }];
}

/// Reads a model into a scene in `out`. `files` are the parts of a 3MF file. Returns nothing, or why not, which the caller
/// frees.
char *model_convert(const char *path, const char *extension, const File *files, size_t count, const char *out) {
    @autoreleasepool {
        NSString *ext = @(extension), *unit = @"";
        NSURL *file = [NSURL fileURLWithPath:@(path)];
        NSError *why = nil;
        SCNScene *scene = nil;
        BOOL upright = YES;
        @try {
            if ([ext isEqual:@"gltf"] || [ext isEqual:@"glb"]) {
                scene = read_gltf(file, &why);
                unit = @"m";
            } else if ([ext isEqual:@"3mf"]) {
                scene = read_3mf(files, count, &unit);
                upright = NO;
            } else if ([ext isEqual:@"stl"]) {
                scene = read_stl(file, &why);
                upright = NO;
            } else {
                scene = read_apple(file, ext, &why);
                // Printers and scanners have their third axis up.
                upright = ![ext isEqual:@"ply"];
            }
            if (!scene) return strdup((why.localizedDescription ?: @"it is damaged").UTF8String);
            BOOL bare = [ext isEqual:@"ply"];
            if ([ext isEqual:@"obj"]) {
                // Without a material, Apple's is a white that hides the shape.
                NSData *text = [NSData dataWithContentsOfURL:file options:NSDataReadingMappedIfSafe error:nil];
                bare = [text rangeOfData:[NSData dataWithBytes:"usemtl" length:6] options:0 range:NSMakeRange(0, text.length)].location == NSNotFound;
            }
            __block BOOL any = NO;
            every(scene.rootNode, ^(SCNNode *n) {
                n.camera = nil;
                n.light = nil;
                any |= n.geometry.geometryElements.count > 0;
                for (SCNGeometry *g = n.geometry; g; g = nil) {
                    if (bare || !g.materials.count) {
                        BOOL coloured = [g geometrySourcesForSemantic:SCNGeometrySourceSemanticColor].count > 0;
                        SCNMaterial *m = plain_material();
                        if (coloured) m.diffuse.contents = NSColor.whiteColor;
                        g.materials = @[ m ];
                    }
                    for (SCNGeometryElement *e in g.geometryElements) {
                        if (e.primitiveType != SCNGeometryPrimitiveTypePoint) continue;
                        e.pointSize = 3;
                        e.minimumPointScreenSpaceRadius = 1.5;
                        e.maximumPointScreenSpaceRadius = 6;
                        g.firstMaterial.lightingModelName = SCNLightingModelConstant;
                    }
                }
            });
            if (!any) return strdup("there are no shapes in it");
            scene.rootNode.name = [NSString stringWithFormat:@"%@\t%d", unit, upright];
            NSData *data = [NSKeyedArchiver archivedDataWithRootObject:scene requiringSecureCoding:YES error:&why];
            if (!data || ![data writeToFile:@(out) options:0 error:&why]) return strdup((why.localizedDescription ?: @"it can't be kept").UTF8String);
            return NULL;
        } @catch (NSException *e) {
            return strdup((e.reason ?: @"it is damaged").UTF8String);
        }
    }
}

// The window's side.

@interface AbModelView : SCNView
@end

@implementation AbModelView
// Files dragged from Finder are for the panels under this view.
- (void)registerForDraggedTypes:(NSArray *)types {
}

- (void)keyDown:(NSEvent *)event {
    [self.window.contentView keyDown:event];
}
@end

@interface AbModel : NSObject
@end

@implementation AbModel {
@public
    AbModelView *view;
    SCNScene *scene;
    /// Turns the model upright.
    SCNNode *turn, *grid, *eye;
    SCNVector3 middle;
    CGFloat radius;
}

/// The camera at a distance that shows all of the model, looking from `from`.
- (void)look:(SCNVector3)from animated:(BOOL)animated {
    SCNNode *node = [SCNNode node];
    node.camera = [SCNCamera camera];
    node.camera.fieldOfView = 35;
    node.camera.automaticallyAdjustsZRange = YES;
    CGFloat l = sqrt(from.x * from.x + from.y * from.y + from.z * from.z), far = radius / sin(35 * M_PI / 360) * 1.05;
    CGFloat narrow = view.bounds.size.width / MAX(1, view.bounds.size.height);
    if (narrow < 1 && narrow > 0.1) far /= narrow;
    node.position = SCNVector3Make(middle.x + from.x / l * far, middle.y + from.y / l * far, middle.z + from.z / l * far);
    [node lookAt:middle up:fabs(from.x) + fabs(from.z) < 0.01 ? SCNVector3Make(0, 0, -1) : SCNVector3Make(0, 1, 0) localFront:SCNVector3Make(0, 0, -1)];
    [view.defaultCameraController stopInertia];
    [SCNTransaction begin];
    SCNTransaction.animationDuration = animated ? 0.35 : 0;
    view.pointOfView = node;
    [SCNTransaction commit];
    eye = node;
    view.defaultCameraController.target = middle;
}

/// Lines on the ground, as far apart as a round number.
- (void)ground:(SCNVector3)low high:(SCNVector3)high dark:(BOOL)dark {
    [grid removeFromParentNode];
    CGFloat span = MAX(high.x - low.x, high.z - low.z);
    if (span <= 0) span = radius;
    CGFloat step = pow(10, floor(log10(span / 4)));
    if (span / step > 20) step *= 5;
    else if (span / step > 10) step *= 2;
    int half = (int)ceil(span * 0.9 / step);
    CGFloat x = round(middle.x / step) * step, z = round(middle.z / step) * step, reach = half * step;
    NSMutableData *points = [NSMutableData new], *order = [NSMutableData new];
    uint32_t n = 0;
    for (int i = -half; i <= half; i++) {
        float ends[4][3] = { { (float)(x + i * step), 0, (float)(z - reach) }, { (float)(x + i * step), 0, (float)(z + reach) },
                             { (float)(x - reach), 0, (float)(z + i * step) }, { (float)(x + reach), 0, (float)(z + i * step) } };
        [points appendBytes:ends length:sizeof ends];
        for (int k = 0; k < 4; k++, n++) [order appendBytes:&n length:4];
    }
    SCNGeometryElement *e = [SCNGeometryElement geometryElementWithData:order primitiveType:SCNGeometryPrimitiveTypeLine primitiveCount:n / 2 bytesPerIndex:4];
    SCNGeometry *g = [SCNGeometry geometryWithSources:@[ source(points, SCNGeometrySourceSemanticVertex, 3) ] elements:@[ e ]];
    g.firstMaterial.lightingModelName = SCNLightingModelConstant;
    g.firstMaterial.diffuse.contents = [NSColor colorWithWhite:dark ? 1 : 0 alpha:dark ? 0.16 : 0.13];
    g.firstMaterial.writesToDepthBuffer = NO;
    grid = [SCNNode nodeWithGeometry:g];
    grid.position = SCNVector3Make(0, low.y - radius * 0.001, 0);
    grid.renderingOrder = -1;
    [scene.rootNode addChildNode:grid];
}
@end

/// A soft room to light things with, brighter above.
static NSImage *room(void) {
    return [NSImage imageWithSize:NSMakeSize(256, 128) flipped:NO drawingHandler:^BOOL(NSRect r) {
        NSGradient *g = [[NSGradient alloc] initWithColorsAndLocations:[NSColor colorWithWhite:0.28 alpha:1], 0.0, [NSColor colorWithWhite:0.5 alpha:1], 0.48,
                                                                       [NSColor colorWithWhite:0.72 alpha:1], 0.55, [NSColor colorWithWhite:0.95 alpha:1], 1.0, nil];
        [g drawInRect:r angle:90];
        [[NSColor whiteColor] setFill];
        [[NSBezierPath bezierPathWithRoundedRect:NSMakeRect(30, 82, 46, 24) xRadius:6 yRadius:6] fill];
        [[NSBezierPath bezierPathWithRoundedRect:NSMakeRect(160, 76, 60, 18) xRadius:6 yRadius:6] fill];
        return YES;
    }];
}

/// The scene that `model_convert` wrote, or NULL. Works on any thread.
void *model_read(const char *path) {
    @autoreleasepool {
        NSData *data = [NSData dataWithContentsOfFile:@(path)];
        SCNScene *scene = data ? [NSKeyedUnarchiver unarchivedObjectOfClass:SCNScene.class fromData:data error:nil] : nil;
        return scene ? (__bridge_retained void *)scene : NULL;
    }
}

void model_drop(void *scene) {
    SCNScene *gone = (__bridge_transfer SCNScene *)scene;
    (void)gone;
}

/// The names of the animations, without what they move.
static NSArray<NSString *> *clips(SCNScene *scene) {
    NSMutableOrderedSet *all = [NSMutableOrderedSet new];
    every(scene.rootNode, ^(SCNNode *n) {
        for (NSString *key in n.animationKeys) {
            NSArray *parts = [key componentsSeparatedByString:@" "];
            BOOL ours = parts.count >= 3 && [parts[0] length] == 3 && [parts[0] intValue] < 1000;
            [all addObject:ours ? [NSString stringWithFormat:@"%@ %@", parts[0], [[parts subarrayWithRange:NSMakeRange(2, parts.count - 2)] componentsJoinedByString:@" "]] : @"000 "];
        }
    });
    return [all.array sortedArrayUsingSelector:@selector(compare:)];
}

/// What is in a scene, and a text with the unit, whether it is upright, and the names of its animations, each on a line.
/// The caller frees the text.
char *model_about(void *from, ModelFacts *out) {
    @autoreleasepool {
        SCNScene *scene = (__bridge SCNScene *)from;
        SCNVector3 low = { 0 }, high = { 0 };
        [scene.rootNode getBoundingBoxMin:&low max:&high];
        __block long triangles = 0, polygons = 0, vertices = 0;
        NSMutableSet *materials = [NSMutableSet new];
        every(scene.rootNode, ^(SCNNode *n) {
            for (SCNGeometryElement *e in n.geometry.geometryElements) triangles += e.primitiveType == SCNGeometryPrimitiveTypeTriangles || e.primitiveType == SCNGeometryPrimitiveTypeTriangleStrip ? e.primitiveCount : 0;
            for (SCNGeometryElement *e in n.geometry.geometryElements) polygons += e.primitiveType == SCNGeometryPrimitiveTypePolygon ? e.primitiveCount : 0;
            vertices += [n.geometry geometrySourcesForSemantic:SCNGeometrySourceSemanticVertex].firstObject.vectorCount;
            [materials addObjectsFromArray:n.geometry.materials ?: @[]];
        });
        NSArray *names = clips(scene);
        *out = (ModelFacts){ { (float)(high.x - low.x), (float)(high.y - low.y), (float)(high.z - low.z) }, (int)MIN(triangles, INT_MAX), (int)MIN(polygons, INT_MAX), (int)MIN(vertices, INT_MAX), (int)materials.count, (int)names.count };
        NSArray *root = [scene.rootNode.name componentsSeparatedByString:@"\t"];
        NSMutableString *text = [NSMutableString stringWithFormat:@"%@\n%@", root.firstObject ?: @"", root.count > 1 ? root[1] : @"1"];
        for (NSString *n in names) [text appendFormat:@"\n%@", [[n substringFromIndex:4] stringByReplacingOccurrencesOfString:@"\n" withString:@" "]];
        return strdup(text.UTF8String ?: "");
    }
}

/// Puts a scene into `holder`.
void *model_new(void *holder, void *from) {
    @autoreleasepool {
        AbModel *m = [AbModel new];
        NSView *in = (__bridge NSView *)holder;
        m->scene = (__bridge_transfer SCNScene *)from;
        m->turn = [SCNNode node];
        for (SCNNode *n in m->scene.rootNode.childNodes.copy) [m->turn addChildNode:n];
        // SceneKit can't move what is on the root itself.
        [m->scene.rootNode addChildNode:m->turn];
        m->scene.lightingEnvironment.contents = room();
        m->scene.lightingEnvironment.intensity = 1.6;
        AbModelView *view = [[AbModelView alloc] initWithFrame:in.bounds options:nil];
        view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        view.scene = m->scene;
        view.allowsCameraControl = YES;
        view.antialiasingMode = SCNAntialiasingModeMultisampling4X;
        view.defaultCameraController.interactionMode = SCNInteractionModeOrbitTurntable;
        view.defaultCameraController.inertiaEnabled = YES;
        SCNNode *lamp = [SCNNode node];
        lamp.light = [SCNLight light];
        lamp.light.type = SCNLightTypeDirectional;
        lamp.light.intensity = 550;
        lamp.eulerAngles = SCNVector3Make(-0.9, 0.6, 0);
        [m->scene.rootNode addChildNode:lamp];
        m->view = view;
        [in addSubview:view];
        return (__bridge_retained void *)m;
    }
}

/// Stands the model on its feet, which are at the bottom of its second or its third axis.
void model_stand(void *model, bool third, bool dark) {
    @autoreleasepool {
        AbModel *m = (__bridge AbModel *)model;
        [m->grid removeFromParentNode];
        m->turn.eulerAngles = SCNVector3Make(third ? -M_PI_2 : 0, 0, 0);
        SCNVector3 low = { 0 }, high = { 0 };
        [m->scene.rootNode getBoundingBoxMin:&low max:&high];
        m->middle = SCNVector3Make((low.x + high.x) / 2, (low.y + high.y) / 2, (low.z + high.z) / 2);
        CGFloat x = high.x - low.x, y = high.y - low.y, z = high.z - low.z;
        m->radius = MAX(1e-6, sqrt(x * x + y * y + z * z) / 2);
        [m ground:low high:high dark:dark];
        [m look:SCNVector3Make(0.8, 0.55, 1) animated:NO];
    }
}

/// `edges` draws the lines of the triangles, alone with `bare`.
/// `back` is a colour as `0xRRGGBB`, or 0 for the usual one.
void model_show(void *model, bool on, bool dark, uint32_t back, bool ground, int edges) {
    @autoreleasepool {
        AbModel *m = (__bridge AbModel *)model;
        m->view.hidden = !on;
        m->view.backgroundColor = back ? [NSColor colorWithSRGBRed:(back >> 16) / 255.0 green:(back >> 8 & 255) / 255.0 blue:(back & 255) / 255.0 alpha:1] : dark ? [NSColor colorWithSRGBRed:0.10 green:0.105 blue:0.12 alpha:1] : [NSColor colorWithSRGBRed:0.93 green:0.935 blue:0.95 alpha:1];
        m->grid.hidden = !ground;
        m->grid.geometry.firstMaterial.diffuse.contents = [NSColor colorWithWhite:dark ? 1 : 0 alpha:dark ? 0.16 : 0.13];
        m->view.debugOptions = edges == 1 ? SCNDebugOptionShowWireframe : edges == 2 ? SCNDebugOptionRenderAsWireframe : 0;
    }
}

/// `h` goes back to the start. `f`, `b`, `l`, `r`, `t` and `u` look from the front, back, left, right, top and below. `+` and
/// `-` go closer and away.
void model_command(void *model, char key) {
    @autoreleasepool {
        AbModel *m = (__bridge AbModel *)model;
        SCNCameraController *c = m->view.defaultCameraController;
        switch (key) {
            case 'h': return [m look:SCNVector3Make(0.8, 0.55, 1) animated:YES];
            case 'f': return [m look:SCNVector3Make(0, 0, 1) animated:YES];
            case 'b': return [m look:SCNVector3Make(0, 0, -1) animated:YES];
            case 'l': return [m look:SCNVector3Make(-1, 0, 0) animated:YES];
            case 'r': return [m look:SCNVector3Make(1, 0, 0) animated:YES];
            case 't': return [m look:SCNVector3Make(0, 1, 0) animated:YES];
            case 'u': return [m look:SCNVector3Make(0, -1, 0) animated:YES];
            case '<': return [c rotateByX:12 Y:0];
            case '>': return [c rotateByX:-12 Y:0];
            case '^': return [c rotateByX:0 Y:12];
            case 'v': return [c rotateByX:0 Y:-12];
        }
        SCNNode *eye = m->view.pointOfView;
        SCNVector3 p = eye.position, t = m->middle;
        CGFloat by = key == '+' ? 0.8 : 1.25;
        [SCNTransaction begin];
        SCNTransaction.animationDuration = 0.15;
        eye.position = SCNVector3Make(t.x + (p.x - t.x) * by, t.y + (p.y - t.y) * by, t.z + (p.z - t.z) * by);
        [SCNTransaction commit];
    }
}

/// Plays animation number `clip` only, or holds it still.
void model_play(void *model, int clip, bool play) {
    @autoreleasepool {
        AbModel *m = (__bridge AbModel *)model;
        every(m->scene.rootNode, ^(SCNNode *n) {
            for (NSString *key in n.animationKeys) {
                SCNAnimationPlayer *p = [n animationPlayerForKey:key];
                BOOL ours = key.length > 4 && [key characterAtIndex:3] == ' ' && isdigit([key characterAtIndex:0]);
                BOOL this = !ours || key.intValue == clip;
                p.blendFactor = this ? 1 : 0;
                p.paused = !play || !this;
                if (this && play) [p play];
            }
        });
        m->scene.paused = !play;
        m->view.playing = play;
        m->view.loops = YES;
    }
}

void model_close(void *model) {
    @autoreleasepool {
        AbModel *m = (__bridge_transfer AbModel *)model;
        m->view.scene = nil;
        [m->view removeFromSuperview];
    }
}

// Writing a model as another type

/// Triangles of one material: places, directions and colour.
@interface AbPiece : NSObject {
@public
    NSMutableData *places, *turns;
    float colour[4];
}
@end

@implementation AbPiece
@end

/// All the triangles of a scene, sorted by their colour. `moved` turns the third axis up or down as the new file wants it.
static NSArray<AbPiece *> *pieces_of(SCNScene *scene, SCNMatrix4 moved) {
    NSMutableDictionary<NSString *, AbPiece *> *all = [NSMutableDictionary new];
    NSMutableArray<AbPiece *> *order = [NSMutableArray new];
    every(scene.rootNode, ^(SCNNode *node) {
        SCNGeometry *g = node.geometry;
        SCNGeometrySource *v = [g geometrySourcesForSemantic:SCNGeometrySourceSemanticVertex].firstObject;
        if (!v || node.hidden || v.bytesPerComponent != 4 || !v.floatComponents || v.componentsPerVector < 3) return;
        SCNMatrix4 m = SCNMatrix4Mult(node.worldTransform, moved);
        // A mirrored part has its triangles the wrong way round.
        double turned = m.m11 * (m.m22 * m.m33 - m.m23 * m.m32) - m.m12 * (m.m21 * m.m33 - m.m23 * m.m31) + m.m13 * (m.m21 * m.m32 - m.m22 * m.m31);
        const uint8_t *from = v.data.bytes;
        for (NSUInteger e = 0; e < g.geometryElements.count; e++) {
            SCNGeometryElement *element = g.geometryElements[e];
            SCNMaterial *material = g.materials.count ? g.materials[e % g.materials.count] : nil;
            float c[4] = { 0.8f, 0.8f, 0.8f, 1 };
            NSColor *colour = [material.diffuse.contents isKindOfClass:NSColor.class] ? [material.diffuse.contents colorUsingColorSpace:NSColorSpace.sRGBColorSpace] : nil;
            if (colour) for (int i = 0; i < 3; i++) c[i] = (float)(i == 0 ? colour.redComponent : i == 1 ? colour.greenComponent : colour.blueComponent);
            if (material && material.transparency < 1) c[3] = (float)material.transparency;
            NSString *key = [NSString stringWithFormat:@"%.3f %.3f %.3f %.3f", c[0], c[1], c[2], c[3]];
            AbPiece *piece = all[key];
            if (!piece) {
                piece = all[key] = [AbPiece new];
                piece->places = [NSMutableData new];
                piece->turns = [NSMutableData new];
                memcpy(piece->colour, c, sizeof c);
                [order addObject:piece];
            }
            const uint8_t *index = element.data.bytes;
            NSInteger each = element.bytesPerIndex, length = (NSInteger)element.data.length / MAX(each, 1), count = element.primitiveCount;
            uint32_t (^at)(NSInteger) = ^uint32_t(NSInteger i) {
                if (i < 0 || i >= length) return UINT32_MAX;
                return each == 1 ? index[i] : each == 2 ? ((const uint16_t *)index)[i] : ((const uint32_t *)index)[i];
            };
            void (^put)(uint32_t, uint32_t, uint32_t) = ^(uint32_t a, uint32_t b, uint32_t d) {
                uint32_t corners[3] = { a, turned < 0 ? d : b, turned < 0 ? b : d };
                float p[9];
                for (int i = 0; i < 3; i++) {
                    if (corners[i] >= (NSUInteger)v.vectorCount) return;
                    size_t place = (size_t)(v.dataOffset + v.dataStride * (NSInteger)corners[i]);
                    if (place + 12 > v.data.length) return;
                    float q[3];
                    memcpy(q, from + place, 12);
                    p[i * 3] = (float)(q[0] * m.m11 + q[1] * m.m21 + q[2] * m.m31 + m.m41);
                    p[i * 3 + 1] = (float)(q[0] * m.m12 + q[1] * m.m22 + q[2] * m.m32 + m.m42);
                    p[i * 3 + 2] = (float)(q[0] * m.m13 + q[1] * m.m23 + q[2] * m.m33 + m.m43);
                }
                for (int i = 0; i < 9; i++) if (!isfinite(p[i])) return;
                float x[3] = { p[3] - p[0], p[4] - p[1], p[5] - p[2] }, y[3] = { p[6] - p[0], p[7] - p[1], p[8] - p[2] };
                float n[3] = { x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0] };
                float size = sqrtf(n[0] * n[0] + n[1] * n[1] + n[2] * n[2]);
                if (!(size > 0)) return;
                for (int i = 0; i < 3; i++) n[i] /= size;
                [piece->places appendBytes:p length:36];
                [piece->turns appendBytes:n length:12];
            };
            if (element.primitiveType == SCNGeometryPrimitiveTypeTriangles) {
                for (NSInteger i = 0; i < count; i++) put(at(i * 3), at(i * 3 + 1), at(i * 3 + 2));
            } else if (element.primitiveType == SCNGeometryPrimitiveTypeTriangleStrip) {
                for (NSInteger i = 0; i < count; i++) put(at(i), at(i + 1 + (i & 1)), at(i + 2 - (i & 1)));
            } else if (element.primitiveType == SCNGeometryPrimitiveTypePolygon) {
                for (NSInteger i = 0, from = count; i < count; from += at(i), i++) {
                    if (at(i) == UINT32_MAX) break;
                    for (NSInteger k = 1; k + 1 < (NSInteger)at(i); k++) put(at(from), at(from + k), at(from + k + 1));
                }
            }
        }
    });
    NSMutableArray *full = [NSMutableArray new];
    for (AbPiece *p in order) if (p->places.length) [full addObject:p];
    return full;
}

static void line(NSMutableData *out, NSString *format, ...) {
    va_list all;
    va_start(all, format);
    [out appendData:[[[NSString alloc] initWithFormat:format arguments:all] dataUsingEncoding:NSUTF8StringEncoding]];
    va_end(all);
}

/// Corners that are in the same place, as one. Returns the places, and the corner of each triangle in `order`.
static NSData *shared(NSData *places, NSMutableData *order) {
    NSMutableData *out = [NSMutableData new];
    NSMutableDictionary<NSData *, NSNumber *> *seen = [NSMutableDictionary new];
    for (NSUInteger i = 0; i < places.length / 12; i++) {
        @autoreleasepool {
            NSData *key = [NSData dataWithBytes:(const char *)places.bytes + i * 12 length:12];
            NSNumber *had = seen[key];
            if (!had) {
                had = seen[key] = @(out.length / 12);
                [out appendData:key];
            }
            uint32_t n = had.unsignedIntValue;
            [order appendBytes:&n length:4];
        }
    }
    return out;
}

static float bright(float v) { return v <= 0.04045f ? v / 12.92f : powf((v + 0.055f) / 1.055f, 2.4f); }

static NSData *write_glb(NSArray<AbPiece *> *pieces) {
    NSMutableData *body = [NSMutableData new];
    NSMutableArray *views = [NSMutableArray new], *lists = [NSMutableArray new], *materials = [NSMutableArray new], *parts = [NSMutableArray new];
    for (AbPiece *p in pieces) {
        NSUInteger count = p->places.length / 12;
        float low[3] = { INFINITY, INFINITY, INFINITY }, high[3] = { -INFINITY, -INFINITY, -INFINITY };
        const float *f = p->places.bytes;
        for (NSUInteger i = 0; i < count * 3; i++) low[i % 3] = fminf(low[i % 3], f[i]), high[i % 3] = fmaxf(high[i % 3], f[i]);
        [views addObject:@{ @"buffer" : @0, @"byteOffset" : @(body.length), @"byteLength" : @(p->places.length), @"target" : @34962 }];
        [body appendData:p->places];
        [views addObject:@{ @"buffer" : @0, @"byteOffset" : @(body.length), @"byteLength" : @(p->places.length), @"target" : @34962 }];
        for (NSUInteger i = 0; i < count; i++) [body appendBytes:(const char *)p->turns.bytes + i / 3 * 12 length:12];
        [lists addObject:@{ @"bufferView" : @(views.count - 2), @"componentType" : @5126, @"count" : @(count), @"type" : @"VEC3", @"min" : @[ @(low[0]), @(low[1]), @(low[2]) ], @"max" : @[ @(high[0]), @(high[1]), @(high[2]) ] }];
        [lists addObject:@{ @"bufferView" : @(views.count - 1), @"componentType" : @5126, @"count" : @(count), @"type" : @"VEC3" }];
        NSMutableDictionary *m = [@{ @"doubleSided" : @YES, @"pbrMetallicRoughness" : @{ @"baseColorFactor" : @[ @(bright(p->colour[0])), @(bright(p->colour[1])), @(bright(p->colour[2])), @(p->colour[3]) ], @"metallicFactor" : @0, @"roughnessFactor" : @0.7 } } mutableCopy];
        if (p->colour[3] < 1) m[@"alphaMode"] = @"BLEND";
        [parts addObject:@{ @"attributes" : @{ @"POSITION" : @(lists.count - 2), @"NORMAL" : @(lists.count - 1) }, @"material" : @(materials.count) }];
        [materials addObject:m];
    }
    NSMutableData *json = [[NSJSONSerialization dataWithJSONObject:@{
        @"asset" : @{ @"version" : @"2.0", @"generator" : @"AB+" }, @"scene" : @0, @"scenes" : @[ @{ @"nodes" : @[ @0 ] } ], @"nodes" : @[ @{ @"mesh" : @0 } ],
        @"meshes" : @[ @{ @"primitives" : parts } ], @"materials" : materials, @"accessors" : lists, @"bufferViews" : views, @"buffers" : @[ @{ @"byteLength" : @(body.length) } ],
    } options:0 error:nil] mutableCopy];
    while (json.length % 4) [json appendBytes:" " length:1];
    NSMutableData *out = [NSMutableData new];
    uint32_t head[5] = { 0x46546C67, 2, (uint32_t)(28 + json.length + body.length), (uint32_t)json.length, 0x4E4F534A }, next[2] = { (uint32_t)body.length, 0x004E4942 };
    [out appendBytes:head length:20];
    [out appendData:json];
    [out appendBytes:next length:8];
    [out appendData:body];
    return out;
}

static NSData *write_stl(NSArray<AbPiece *> *pieces) {
    NSMutableData *out = [NSMutableData dataWithLength:84];
    uint32_t count = 0;
    for (AbPiece *p in pieces) {
        NSUInteger n = p->places.length / 36;
        for (NSUInteger i = 0; i < n; i++) {
            [out appendBytes:(const char *)p->turns.bytes + i * 12 length:12];
            [out appendBytes:(const char *)p->places.bytes + i * 36 length:36];
            [out appendBytes:"\0" length:2];
        }
        count += n;
    }
    memcpy(out.mutableBytes, "Written by AB+", 14);
    memcpy((char *)out.mutableBytes + 80, &count, 4);
    return out;
}

static NSData *write_ply(NSArray<AbPiece *> *pieces) {
    NSMutableData *corners = [NSMutableData new], *faces = [NSMutableData new];
    uint32_t base = 0, count = 0;
    for (AbPiece *p in pieces) {
        NSMutableData *order = [NSMutableData new];
        NSData *places = shared(p->places, order);
        uint8_t c[3] = { (uint8_t)(p->colour[0] * 255 + 0.5f), (uint8_t)(p->colour[1] * 255 + 0.5f), (uint8_t)(p->colour[2] * 255 + 0.5f) };
        for (NSUInteger i = 0; i < places.length / 12; i++) {
            [corners appendBytes:(const char *)places.bytes + i * 12 length:12];
            [corners appendBytes:c length:3];
        }
        const uint32_t *o = order.bytes;
        for (NSUInteger i = 0; i < order.length / 12; i++, count++) {
            uint32_t face[3] = { o[i * 3] + base, o[i * 3 + 1] + base, o[i * 3 + 2] + base };
            [faces appendBytes:"\3" length:1];
            [faces appendBytes:face length:12];
        }
        base += places.length / 12;
    }
    NSMutableData *out = [NSMutableData new];
    line(out, @"ply\nformat binary_little_endian 1.0\ncomment Written by AB+\nelement vertex %u\nproperty float x\nproperty float y\nproperty float z\n"
              @"property uchar red\nproperty uchar green\nproperty uchar blue\nelement face %u\nproperty list uchar uint vertex_indices\nend_header\n", base, count);
    [out appendData:corners];
    [out appendData:faces];
    return out;
}

/// Wavefront, whose colours are in a file of their own.
static NSData *write_obj(NSArray<AbPiece *> *pieces, NSString *colours, NSMutableData *materials) {
    NSMutableData *out = [NSMutableData new];
    line(out, @"# Written by AB+\nmtllib %@\n", colours);
    uint32_t base = 1;
    for (NSUInteger k = 0; k < pieces.count; k++) {
        AbPiece *p = pieces[k];
        line(materials, @"newmtl colour_%lu\nKd %.4f %.4f %.4f\nd %.3f\n\n", k + 1, p->colour[0], p->colour[1], p->colour[2], p->colour[3]);
        NSMutableData *order = [NSMutableData new];
        NSData *places = shared(p->places, order);
        const float *f = places.bytes;
        line(out, @"o part_%lu\nusemtl colour_%lu\n", k + 1, k + 1);
        for (NSUInteger i = 0; i < places.length / 12; i++) @autoreleasepool { line(out, @"v %.7g %.7g %.7g\n", f[i * 3], f[i * 3 + 1], f[i * 3 + 2]); }
        const uint32_t *o = order.bytes;
        for (NSUInteger i = 0; i < order.length / 12; i++) @autoreleasepool { line(out, @"f %u %u %u\n", o[i * 3] + base, o[i * 3 + 1] + base, o[i * 3 + 2] + base); }
        base += places.length / 12;
    }
    return out;
}

/// The part of a 3MF file that has the shapes. The caller puts it in its ZIP.
static NSData *write_3mf(NSArray<AbPiece *> *pieces, NSString *unit) {
    NSMutableData *out = [NSMutableData new];
    line(out, @"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"%@\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\"><resources><basematerials id=\"1\">", unit);
    for (AbPiece *p in pieces) line(out, @"<base name=\"colour\" displaycolor=\"#%02X%02X%02X%02X\"/>", (int)(p->colour[0] * 255 + 0.5f), (int)(p->colour[1] * 255 + 0.5f), (int)(p->colour[2] * 255 + 0.5f), (int)(p->colour[3] * 255 + 0.5f));
    line(out, @"</basematerials>");
    for (NSUInteger k = 0; k < pieces.count; k++) {
        NSMutableData *order = [NSMutableData new];
        NSData *places = shared(pieces[k]->places, order);
        const float *f = places.bytes;
        line(out, @"<object id=\"%lu\" type=\"model\" pid=\"1\" pindex=\"%lu\"><mesh><vertices>", k + 2, k);
        for (NSUInteger i = 0; i < places.length / 12; i++) @autoreleasepool { line(out, @"<vertex x=\"%.7g\" y=\"%.7g\" z=\"%.7g\"/>", f[i * 3], f[i * 3 + 1], f[i * 3 + 2]); }
        line(out, @"</vertices><triangles>");
        const uint32_t *o = order.bytes;
        for (NSUInteger i = 0; i < order.length / 12; i++) @autoreleasepool {
            if (o[i * 3] != o[i * 3 + 1] && o[i * 3 + 1] != o[i * 3 + 2] && o[i * 3] != o[i * 3 + 2]) line(out, @"<triangle v1=\"%u\" v2=\"%u\" v3=\"%u\"/>", o[i * 3], o[i * 3 + 1], o[i * 3 + 2]);
        }
        line(out, @"</triangles></mesh></object>");
    }
    line(out, @"</resources><build>");
    for (NSUInteger k = 0; k < pieces.count; k++) line(out, @"<item objectid=\"%lu\"/>", k + 2);
    line(out, @"</build></model>");
    return out;
}

/// Whether the file has a model in it, and not just its pictures.
static BOOL has_model(NSURL *file) {
    NSData *data = [NSData dataWithContentsOfURL:file];
    for (NSString *ending in @[ @".usdc", @".usda", @".usd" ]) {
        if ([data rangeOfData:[ending dataUsingEncoding:NSUTF8StringEncoding] options:0 range:NSMakeRange(0, data.length)].length) return YES;
    }
    return NO;
}

/// Writes the scene in the file `from`, which `model_convert` made, as `type` to the path `out`. Returns nothing, or why not,
/// which the caller frees.
char *model_write(const char *from, const char *type, const char *out) {
    @autoreleasepool {
        @try {
            NSError *why = nil;
            NSData *data = [NSData dataWithContentsOfFile:@(from) options:0 error:&why];
            SCNScene *scene = data ? [NSKeyedUnarchiver unarchivedObjectOfClass:SCNScene.class fromData:data error:&why] : nil;
            if (!scene) return strdup("it is damaged");
            NSString *kind = @(type);
            NSURL *to = [NSURL fileURLWithPath:@(out)];
            NSArray<NSString *> *facts = [scene.rootNode.name ?: @"" componentsSeparatedByString:@"\t"];
            BOOL upright = ![facts.lastObject isEqual:@"0"];
            if ([@[ @"usdz", @"dae", @"scn" ] containsObject:kind]) {
                // These have the second axis up.
                if (!upright) {
                    SCNNode *turned = [SCNNode node];
                    for (SCNNode *n in scene.rootNode.childNodes.copy) [turned addChildNode:n];
                    turned.eulerAngles = SCNVector3Make(-M_PI_2, 0, 0);
                    [scene.rootNode addChildNode:turned];
                }
                __block NSError *failed = nil;
                BOOL ok = [scene writeToURL:to options:nil delegate:nil progressHandler:^(float done, NSError *e, BOOL *stop) { if (e) failed = e; }];
                // It can write only the pictures and call that a success.
                if ([kind isEqual:@"usdz"] && !has_model(to)) return strdup("macOS can't write this model as USDZ");
                if (ok && !failed && [NSFileManager.defaultManager fileExistsAtPath:to.path]) return NULL;
                return strdup((failed.localizedDescription ?: @"macOS can't write this type").UTF8String);
            }
            // Printers have the third axis up, and everything else the second.
            BOOL third = [@[ @"stl", @"3mf", @"ply" ] containsObject:kind];
            SCNMatrix4 moved = third == !upright ? SCNMatrix4Identity : SCNMatrix4MakeRotation(third ? M_PI_2 : -M_PI_2, 1, 0, 0);
            // glTF counts in metres, and programs for printers take STL for millimetres.
            double metres = [@{ @"m" : @1, @"cm" : @0.01, @"mm" : @0.001, @"in" : @0.0254, @"ft" : @0.3048, @"µm" : @1e-6 }[facts.firstObject ?: @""] doubleValue];
            double size = metres == 0 ? 1 : [kind isEqual:@"glb"] ? metres : [kind isEqual:@"stl"] ? metres * 1000 : 1;
            moved = SCNMatrix4Mult(moved, SCNMatrix4MakeScale(size, size, size));
            NSArray *pieces = pieces_of(scene, moved);
            if (!pieces.count) return strdup("it has no surfaces, only points or lines");
            NSData *done = nil;
            if ([kind isEqual:@"stl"]) done = write_stl(pieces);
            else if ([kind isEqual:@"ply"]) done = write_ply(pieces);
            else if ([kind isEqual:@"glb"]) done = write_glb(pieces);
            else if ([kind isEqual:@"3mf"]) done = write_3mf(pieces, @{ @"m" : @"meter", @"cm" : @"centimeter", @"in" : @"inch", @"ft" : @"foot", @"µm" : @"micron" }[facts.firstObject] ?: @"millimeter");
            else if ([kind isEqual:@"obj"]) {
                NSURL *colours = [to.URLByDeletingPathExtension URLByAppendingPathExtension:@"mtl"];
                NSMutableData *materials = [NSMutableData new];
                done = write_obj(pieces, colours.lastPathComponent, materials);
                if (![materials writeToURL:colours options:0 error:&why]) return strdup(why.localizedDescription.UTF8String);
            }
            if (!done) return strdup("this type can't be written");
            return [done writeToURL:to options:0 error:&why] ? NULL : strdup(why.localizedDescription.UTF8String);
        } @catch (NSException *e) {
            return strdup((e.reason ?: @"it is damaged").UTF8String);
        }
    }
}
