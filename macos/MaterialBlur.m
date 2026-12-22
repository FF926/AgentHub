#import <QuartzCore/QuartzCore.h>
#include <math.h>
#import "Hub.h"

// AppKit owns the effect and its mask. Some versions expose a named Gaussian
// filter on the backdrop. Only touch filters of our empty visual-effect view,
// never the window, the title bar or a layer containing foreground content.
// Return the radius read back, or -1 to request the ordinary material blend.
static double tune(CALayer *layer, NSString *key, double radius) {
    NSArray *filters = [layer valueForKey:key];
    for (NSUInteger i = 0; i < filters.count; ++i) {
        @try {
            id filter = filters[i];
            NSString *type = [filter respondsToSelector:@selector(type)] ? [filter valueForKey:@"type"] : nil;
            NSString *name = [filter respondsToSelector:@selector(name)] ? [filter valueForKey:@"name"] : nil;
            if (![type isEqualToString:@"gaussianBlur"] && ![name isEqualToString:@"gaussianBlur"] &&
                ![name isEqualToString:@"CIGaussianBlur"] && ![name isEqualToString:@"blur"]) continue;
            NSNumber *old = [filter valueForKey:@"inputRadius"];
            if (![old isKindOfClass:NSNumber.class]) continue;
            if (fabs(old.doubleValue - radius) < 0.001) return old.doubleValue;

            if (name.length && ![name containsString:@"."]) {
                NSString *path = [NSString stringWithFormat:@"%@.%@.inputRadius", key, name];
                [layer setValue:@(radius) forKeyPath:path];
            } else {
                // An unnamed filter has no addressable layer key path.
                // Never change a potentially shared material recipe in place.
                id local = [filter copy];
                if (!local || local == filter) continue;
                [local setValue:@(radius) forKey:@"inputRadius"];
                NSMutableArray *updated = [filters mutableCopy];
                updated[i] = local;
                [layer setValue:updated forKey:key];
            }
            NSArray *after = [layer valueForKey:key];
            NSNumber *applied = [after[i] valueForKey:@"inputRadius"];
            if ([applied isKindOfClass:NSNumber.class] && fabs(applied.doubleValue - radius) < 0.001)
                return applied.doubleValue;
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
