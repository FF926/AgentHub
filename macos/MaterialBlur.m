#import <QuartzCore/QuartzCore.h>
#include <math.h>
#import "Hub.h"

// AppKit owns the effect and its mask. Some versions expose a named Gaussian
// filter on the backdrop. Only touch filters of our empty visual-effect view,
// never the window, the title bar or a layer containing foreground content.
// Return the radius read back, or -1 to request the ordinary material blend.
static BOOL matches(id value, double radius) {
    return [value isKindOfClass:NSNumber.class] && fabs([value doubleValue] - radius) < 0.001;
}

static double tune(CALayer *layer, NSString *key, double radius) {
    NSArray *filters = [key isEqualToString:@"filters"] ? layer.filters : layer.backgroundFilters;
    for (NSUInteger i = 0; i < filters.count; ++i) {
        @try {
            id filter = filters[i];
            NSString *name = [filter respondsToSelector:@selector(name)] ? [filter valueForKey:@"name"] : nil;
            if (![@"gaussianBlur" isEqual:name] && ![@"CIGaussianBlur" isEqual:name] && ![@"blur" isEqual:name]) {
                if (![filter respondsToSelector:@selector(type)] ||
                    ![@"gaussianBlur" isEqual:[filter valueForKey:@"type"]]) continue;
            }
            // A material can store the override on its layer while the
            // immutable filter object still reports its original radius.
            if ([name isKindOfClass:NSString.class] && name.length && ![name containsString:@"."]) {
                @try {
                    NSString *path = [NSString stringWithFormat:@"%@.%@.inputRadius", key, name];
                    if (matches([layer valueForKeyPath:path], radius)) return radius;
                    [layer setValue:@(radius) forKeyPath:path];
                    if (matches([layer valueForKeyPath:path], radius)) return radius;
                } @catch (NSException *exception) {
                    // Some backdrops only support replacing the filter array.
                }
            }
            if (matches([filter valueForKey:@"inputRadius"], radius)) return radius;
            id local = [filter copy];
            if (!local || local == filter) continue;
            [local setValue:@(radius) forKey:@"inputRadius"];
            NSMutableArray *updated = [filters mutableCopy];
            updated[i] = local;
            [layer setValue:updated forKey:key];
            NSArray *after = [layer valueForKey:key];
            if (matches([after[i] valueForKey:@"inputRadius"], radius)) return radius;
        } @catch (NSException *exception) {
            // The system material's internal layout is not an AppKit contract.
            // Unsupported filter keys must never crash a user's window.
            continue;
        }
    }
    return -1;
}

double hub_material_radius(CALayer *layer, double radius) {
    if (!layer || !isfinite(radius) || radius < 0 || radius > 64) return -1;
    double result = tune(layer, @"filters", radius);
    if (result < 0) result = tune(layer, @"backgroundFilters", radius);
    if (result >= 0) return result;
    for (CALayer *child in layer.sublayers) {
        result = hub_material_radius(child, radius);
        if (result >= 0) return result;
    }
    return -1;
}
